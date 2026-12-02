//! egui/eframe front-end for Throttle.
//!
//! Consumes `Snapshot`s from the backend (~1/sec) and emits `Command`s back.
//! This file is built against the shared contract in `crate::types` and must
//! not depend on any backend internals beyond the `snapshot_rx` receiver.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::plot::{self, PlotHint};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use eframe::egui::Widget;
use tray_icon::{Icon, TrayIcon};

use crate::tray::{self, TrayAction, TrayRule};

use crate::backend::rules;
use crate::backend::synthetic::{is_shapable, is_system};
use crate::finish_watch::{self, FinishWatch, PowerAction, Transfer};
use crate::settings::{self, Settings, SortColumn, View};
use crate::types::{Command, ProcessStats, Rule, Snapshot};
use crate::units::{GB, KB, MB, humanize_bytes, humanize_rate, settle};
use crate::update_check::{self, UpdateInfo};
use crate::{appearance, autostart, icon, single_instance, theme};

/// Plot line width choices in the View menu: `(points, label)`.
const LINE_WIDTH_CHOICES: [(f32, &str); 3] = [(1.0, "1"), (2.0, "2"), (3.0, "3")];

/// Project links used by the Help menu and the About dialog.
const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");
const APP_VERSION: &str = "1.0";
/// Version of the bundled WinDivert driver (see `vendor/`).
const WINDIVERT_VERSION: &str = "2.2.2";

/// How long a start in the tray waits for the taskbar before staying visible.
const START_HIDDEN_WAIT: Duration = Duration::from_secs(60);

/// Default inner window dimensions (compact width and shorter height so all
/// table columns remain visible without excessive horizontal stretch).
pub const WINDOW_WIDTH: f32 = 1150.0;
pub const WINDOW_HEIGHT: f32 = 510.0;

/// Width of the left navigation sidebar.
const NAV_PANEL_WIDTH: f32 = 166.0;
/// Default width of the right process detail panel.
const DETAIL_PANEL_WIDTH: f32 = 304.0;

/// Width reserved for the folder button in the detail panel header.
const FOLDER_BUTTON_WIDTH: f32 = 44.0;

// ---------------------------------------------------------------------------
// Formatting / parsing helpers
// ---------------------------------------------------------------------------

/// Rate unit for the limit dialog's dropdown (base 1024).
#[derive(Clone, Copy, PartialEq, Eq)]
enum RateUnit {
    Bps,
    KBps,
    MBps,
    GBps,
}

impl RateUnit {
    const ALL: [RateUnit; 4] = [
        RateUnit::Bps,
        RateUnit::KBps,
        RateUnit::MBps,
        RateUnit::GBps,
    ];

    fn label(self) -> &'static str {
        match self {
            RateUnit::Bps => "B/s",
            RateUnit::KBps => "KB/s",
            RateUnit::MBps => "MB/s",
            RateUnit::GBps => "GB/s",
        }
    }

    fn multiplier(self) -> f64 {
        match self {
            RateUnit::Bps => 1.0,
            RateUnit::KBps => KB,
            RateUnit::MBps => MB,
            RateUnit::GBps => GB,
        }
    }

    /// Split a byte rate into (value, unit) using the largest unit >= 1.
    fn decompose(bps: u64) -> (f64, RateUnit) {
        let b = bps as f64;
        if b >= GB {
            (b / GB, RateUnit::GBps)
        } else if b >= MB {
            (b / MB, RateUnit::MBps)
        } else if b >= KB {
            (b / KB, RateUnit::KBps)
        } else {
            (b, RateUnit::Bps)
        }
    }
}

/// What may stay in the limit field: digits and one decimal separator (a
/// dot or a comma), so letters typed or pasted in disappear at once.
fn numeric_input(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut separator = false;
    for c in text.chars() {
        if c.is_ascii_digit() {
            out.push(c);
        } else if (c == '.' || c == ',') && !separator {
            separator = true;
            out.push(c);
        }
    }
    out
}

/// One-line summary of a rule for the table column. A disabled rule reads
/// "Off: " plus what it would do when switched back on.
pub(crate) fn rule_summary(rule: Option<&Rule>) -> String {
    let Some(r) = rule else {
        return "-".to_string();
    };
    let summary = if r.blocked {
        "BLOCKED".to_string()
    } else {
        let mut parts = Vec::new();
        if let Some(d) = r.down_limit {
            parts.push(format!("Dn {}", humanize_rate(d)));
        }
        if let Some(u) = r.up_limit {
            parts.push(format!("Up {}", humanize_rate(u)));
        }
        if parts.is_empty() {
            return "-".to_string();
        }
        parts.join("  ")
    };
    if r.disabled {
        format!("Off: {summary}")
    } else {
        summary
    }
}

/// Whether the process moved any data in the last second.
fn is_active(stats: &ProcessStats) -> bool {
    stats.down_rate > 0 || stats.up_rate > 0
}

/// Whether `stats` matches the filter box text: a case-insensitive
/// substring of the process name or its path. Blank matches everything.
fn matches_filter(stats: &ProcessStats, filter: &str) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty()
        || stats.name.to_lowercase().contains(&needle)
        || stats.exe_path.to_lowercase().contains(&needle)
}

// ---------------------------------------------------------------------------
// Sorting / modal state
// ---------------------------------------------------------------------------

/// A column of the process table, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableColumn {
    Name,
    Flows,
    Down,
    Up,
    DownTotal,
    UpTotal,
    Rule,
}

impl TableColumn {
    const ALL: [TableColumn; 7] = [
        TableColumn::Name,
        TableColumn::Flows,
        TableColumn::Down,
        TableColumn::Up,
        TableColumn::DownTotal,
        TableColumn::UpTotal,
        TableColumn::Rule,
    ];

    fn label(self) -> &'static str {
        match self {
            TableColumn::Name => "Process",
            TableColumn::Flows => "Flows",
            TableColumn::Down => "Down",
            TableColumn::Up => "Up",
            TableColumn::DownTotal => "Total down",
            TableColumn::UpTotal => "Total up",
            TableColumn::Rule => "Rule",
        }
    }

    /// Stable key for the column's saved width in the settings file.
    fn id(self) -> &'static str {
        match self {
            TableColumn::Name => "name",
            TableColumn::Flows => "flows",
            TableColumn::Down => "down",
            TableColumn::Up => "up",
            TableColumn::DownTotal => "down_total",
            TableColumn::UpTotal => "up_total",
            TableColumn::Rule => "rule",
        }
    }

    /// The sort key behind the header, if the column sorts.
    fn sort(self) -> Option<SortColumn> {
        match self {
            TableColumn::Name => Some(SortColumn::Name),
            TableColumn::Flows => Some(SortColumn::Flows),
            TableColumn::Down => Some(SortColumn::Down),
            TableColumn::Up => Some(SortColumn::Up),
            TableColumn::DownTotal => Some(SortColumn::DownTotal),
            TableColumn::UpTotal => Some(SortColumn::UpTotal),
            TableColumn::Rule => None,
        }
    }

    /// Whether the View menu shows the column. The process name always shows.
    fn visible(self, view: &View) -> bool {
        match self {
            TableColumn::Name => true,
            TableColumn::Flows => view.show_flows,
            TableColumn::Down => view.show_down,
            TableColumn::Up => view.show_up,
            TableColumn::DownTotal => view.show_down_total,
            TableColumn::UpTotal => view.show_up_total,
            TableColumn::Rule => view.show_rule,
        }
    }
}

/// Plot options shared by the View menu and the detail plot's right click menu.
/// Returns whether anything changed.
fn plot_options(ui: &mut egui::Ui, view: &mut View) -> bool {
    let mut changed = ui.checkbox(&mut view.plot_fill, "Filled area").changed();
    ui.menu_button("Line width", |ui| {
        for (width, label) in LINE_WIDTH_CHOICES {
            changed |= ui
                .radio_value(&mut view.plot_line_width, width, label)
                .changed();
        }
    });
    changed
}

/// The table columns `view` shows, in display order.
fn visible_columns(view: &View) -> Vec<TableColumn> {
    TableColumn::ALL
        .into_iter()
        .filter(|c| c.visible(view))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Down,
    Up,
}

/// State for the small "set limit" modal window.
struct LimitModal {
    exe_path: String,
    name: String,
    direction: Direction,
    /// Numeric value as typed (empty = unlimited).
    value: String,
    unit: RateUnit,
    error: Option<String>,
}

/// State for the "When transfer finishes" window.
struct FinishModal {
    exe_path: String,
    name: String,
    action: PowerAction,
    transfer: Transfer,
    /// Rate below which the transfer counts as finished, as typed.
    threshold: String,
    unit: RateUnit,
    /// Minutes the rate must stay below the threshold.
    quiet_mins: u32,
    /// Shutdown only: close apps that would hold the shutdown up.
    force: bool,
    error: Option<String>,
}

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

pub struct ThrottleApp {
    snapshot_rx: Receiver<Snapshot>,
    cmd_tx: Sender<Command>,

    last_snapshot: Snapshot,
    selected: Option<String>,
    /// Text of the filter box above the table. Not persisted.
    filter: String,
    /// Ctrl+F was pressed: focus the filter box when it is drawn.
    focus_filter: bool,
    /// User-toggled freeze of the process table's row order.
    freeze_sort: bool,
    /// Whether the pointer is hovering/interacting with the table rows or menu.
    table_interacting: bool,
    /// Cached table body rect from the previous frame for hover detection.
    table_body_rect: Option<egui::Rect>,
    /// Last displayed order of process keys so rows stay pinned while frozen.
    last_row_order: Vec<String>,

    limit_modal: Option<LimitModal>,
    finish_modal: Option<FinishModal>,
    /// The running "When transfer finishes" watch. Never persisted: it is a
    /// one shot for this run, so it cannot fire by surprise on a later one.
    finish_watch: Option<FinishWatch>,
    /// Why the power action failed; shown in the banner until dismissed.
    finish_error: Option<String>,
    active_tab: NavTab,
    theme_category: ThemeCategory,
    shutdown_sent: bool,

    settings: Settings,
    device_name: String,
    windows_version: String,
    /// Accent colours of the active theme (plots, rates, blocked rules).
    accents: theme::Accents,
    /// Palettes imported from colour theme files (`settings.custom_themes`).
    custom_palettes: Vec<theme::Palette>,
    /// Why the last theme import failed; shown until dismissed.
    import_error: Option<String>,
    /// No frame has run yet, so the window level is still to be applied.
    first_frame: bool,
    /// Last frame's state of the detail plot, for the hint by its heading.
    detail_plot_hint: PlotHint,
    /// Small executable icons and friendly names loaded once from Windows.
    process_icons: HashMap<String, egui::TextureHandle>,
    process_names: HashMap<String, String>,
    process_visual_attempted: HashSet<String>,
    /// `None` until the background check of the startup task reports back.
    autostart: Option<bool>,
    autostart_rx: Receiver<bool>,
    autostart_error: Option<String>,

    /// `None` if the tray icon could not be created; the window then never hides.
    tray: Option<TrayIcon>,
    tray_rx: Receiver<TrayAction>,
    /// The rule toggles the tray menu currently shows, to rebuild it on change.
    tray_rules: Vec<TrayRule>,
    /// The tray tooltip currently set, to update it only when the totals change.
    tray_tooltip: String,
    /// The window is hidden to the tray (no taskbar button).
    hidden: bool,
    /// Whether the window was minimised last frame, to catch the moment it is.
    was_minimized: bool,
    /// Hide to the tray once the taskbar exists (`--tray` or "Start minimised"),
    /// unless it has not appeared by this deadline.
    start_hidden: Option<Instant>,
    /// A real exit is under way, so a close request must not go to the tray.
    exiting: bool,

    update_rx: Receiver<UpdateInfo>,
    update: Option<UpdateInfo>,
    update_dismissed: bool,
    update_install: UpdateInstall,
}

/// Progress of an in-app update started from the banner.
enum UpdateInstall {
    Idle,
    Running(Receiver<Result<std::path::PathBuf, String>>),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum NavTab {
    #[default]
    Processes,
    Themes,
    View,
    About,
    More,
    Settings,
}

impl NavTab {
    fn label(self) -> &'static str {
        match self {
            NavTab::Processes => "Processes",
            NavTab::Themes => "Themes",
            NavTab::View => "View",
            NavTab::About => "About",
            NavTab::More => "More",
            NavTab::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ThemeCategory {
    #[default]
    All,
    Editor,
    Dark,
    Light,
    Imported,
}

/// Draw crisp vector icons inside a 16x16 box centred at `center`.
fn draw_nav_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    tab: NavTab,
    color: egui::Color32,
    panel_fill: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.5, color);
    match tab {
        NavTab::Processes => {
            // 2x2 rounded grid tiles.
            for (dx, dy) in [(-5.5, -5.5), (1.0, -5.5), (-5.5, 1.0), (1.0, 1.0)] {
                let rect = egui::Rect::from_min_size(
                    center + egui::vec2(dx, dy),
                    egui::vec2(4.5, 4.5),
                );
                painter.rect_stroke(rect, 1.2, stroke, egui::StrokeKind::Middle);
            }
        }
        NavTab::Themes => {
            // Two overlapping theme swatch cards with a colour dot.
            let back =
                egui::Rect::from_center_size(center + egui::vec2(-2.0, -2.0), egui::vec2(8.5, 9.5));
            let front =
                egui::Rect::from_center_size(center + egui::vec2(2.0, 2.0), egui::vec2(8.5, 9.5));
            painter.rect_stroke(back, 2.0, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(front, 2.0, panel_fill);
            painter.rect_stroke(front, 2.0, stroke, egui::StrokeKind::Middle);
            painter.circle_filled(front.center(), 1.5, color);
        }
        NavTab::View => {
            // Eye outline with iris ring and pupil dot.
            const STEPS: usize = 12;
            let mut top = Vec::with_capacity(STEPS + 1);
            let mut bottom = Vec::with_capacity(STEPS + 1);
            for i in 0..=STEPS {
                let t = i as f32 / STEPS as f32;
                let x = (t - 0.5) * 14.0;
                // Smooth arch peaking at 4.2 px in the centre, meeting at +/-7 px.
                let arch = 4.2 * (std::f32::consts::PI * t).sin();
                top.push(center + egui::vec2(x, -arch));
                bottom.push(center + egui::vec2(x, arch));
            }
            painter.add(egui::Shape::line(top, stroke));
            painter.add(egui::Shape::line(bottom, stroke));
            painter.circle_stroke(center, 2.3, stroke);
            painter.circle_filled(center, 0.9, color);
        }
        NavTab::About => {
            // Circle with centred "i" stem and dot.
            painter.circle_stroke(center, 6.8, stroke);
            painter.circle_filled(center + egui::vec2(0.0, -3.0), 1.05, color);
            painter.line_segment(
                [center + egui::vec2(0.0, -0.5), center + egui::vec2(0.0, 3.6)],
                egui::Stroke::new(1.6, color),
            );
        }
        NavTab::More => {
            // Three evenly spaced horizontal dots.
            for dx in [-4.5, 0.0, 4.5] {
                painter.circle_filled(center + egui::vec2(dx, 0.0), 1.4, color);
            }
        }
        NavTab::Settings => {
            // 8-tooth flat-topped gear polygon + centre ring.
            const TEETH: usize = 8;
            let mut points = Vec::with_capacity(TEETH * 4);
            let r_in = 4.8;
            let r_out = 7.0;
            let half_tooth = 0.16;
            let valley_start = 0.28;
            for i in 0..TEETH {
                let a = i as f32 * std::f32::consts::TAU / TEETH as f32;
                let next_a = (i + 1) as f32 * std::f32::consts::TAU / TEETH as f32;
                for (angle, r) in [
                    (a - half_tooth, r_out),
                    (a + half_tooth, r_out),
                    (a + valley_start, r_in),
                    (next_a - valley_start, r_in),
                ] {
                    points.push(center + egui::vec2(angle.cos() * r, angle.sin() * r));
                }
            }
            painter.add(egui::Shape::closed_line(points, stroke));
            painter.circle_stroke(center, 2.2, stroke);
        }
    }
}

/// Draw a sidebar navigation item with fixed icon slot and left-aligned text
/// so labels never collide with icons regardless of label length.
fn nav_button(
    ui: &mut egui::Ui,
    tab: NavTab,
    selected: bool,
    accent: egui::Color32,
) -> egui::Response {
    let desired = egui::vec2(ui.available_width(), 36.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let hovered = response.hovered();
        let bg = if selected {
            if hovered {
                visuals.widgets.hovered.weak_bg_fill
            } else {
                visuals.widgets.inactive.weak_bg_fill
            }
        } else if hovered {
            visuals.widgets.hovered.weak_bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        let fg = if selected {
            visuals.strong_text_color()
        } else if hovered {
            visuals.widgets.hovered.fg_stroke.color
        } else {
            visuals.text_color()
        };
        let radius = visuals.widgets.inactive.corner_radius;
        let painter = ui.painter();
        if bg != egui::Color32::TRANSPARENT {
            painter.rect_filled(rect, radius, bg);
        }
        if selected {
            let bar = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 3.0, rect.center().y),
                egui::vec2(3.0, 18.0),
            );
            painter.rect_filled(bar, 1.5, accent);
        }
        let icon_center = egui::pos2(rect.left() + 21.0, rect.center().y);
        draw_nav_icon(painter, icon_center, tab, fg, visuals.panel_fill);

        let text_pos = egui::pos2(rect.left() + 38.0, rect.center().y);
        let font_id = egui::TextStyle::Button.resolve(ui.style());
        painter.text(text_pos, egui::Align2::LEFT_CENTER, tab.label(), font_id, fg);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
enum ActionButtonIcon {
    Download,
    Upload,
    DisableRule,
    EnableRule,
    RemoveRule,
}

/// Draw crisp vector icons inside the detail panel's action buttons.
fn draw_action_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    icon: ActionButtonIcon,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.6, color);
    match icon {
        ActionButtonIcon::Download => {
            painter.line_segment(
                [center + egui::vec2(0.0, -5.0), center + egui::vec2(0.0, 1.5)],
                stroke,
            );
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-3.2, -1.5),
                    center + egui::vec2(0.0, 2.0),
                    center + egui::vec2(3.2, -1.5),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-4.8, 3.0),
                    center + egui::vec2(-4.8, 4.8),
                    center + egui::vec2(4.8, 4.8),
                    center + egui::vec2(4.8, 3.0),
                ],
                stroke,
            ));
        }
        ActionButtonIcon::Upload => {
            painter.line_segment(
                [center + egui::vec2(0.0, 2.0), center + egui::vec2(0.0, -4.8)],
                stroke,
            );
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-3.2, -1.8),
                    center + egui::vec2(0.0, -5.0),
                    center + egui::vec2(3.2, -1.8),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-4.8, 3.0),
                    center + egui::vec2(-4.8, 4.8),
                    center + egui::vec2(4.8, 4.8),
                    center + egui::vec2(4.8, 3.0),
                ],
                stroke,
            ));
        }
        ActionButtonIcon::DisableRule => {
            painter.circle_stroke(center, 5.2, stroke);
            painter.line_segment(
                [center + egui::vec2(-3.5, 3.5), center + egui::vec2(3.5, -3.5)],
                stroke,
            );
        }
        ActionButtonIcon::EnableRule => {
            painter.circle_stroke(center, 5.2, stroke);
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-2.4, 0.2),
                    center + egui::vec2(-0.5, 2.2),
                    center + egui::vec2(2.8, -2.0),
                ],
                stroke,
            ));
        }
        ActionButtonIcon::RemoveRule => {
            painter.line_segment(
                [center + egui::vec2(-4.0, -4.0), center + egui::vec2(4.0, 4.0)],
                stroke,
            );
            painter.line_segment(
                [center + egui::vec2(4.0, -4.0), center + egui::vec2(-4.0, 4.0)],
                stroke,
            );
        }
    }
}

/// Action button with a crisp vector icon and centred label.
fn detail_action_button(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    icon: ActionButtonIcon,
    accent: egui::Color32,
    enabled: bool,
) -> egui::Response {
    let desired = egui::vec2(width, 32.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (bg, bg_stroke, corner_radius, text_color, icon_color) = if enabled {
            let v = ui.style().interact(&response);
            (v.weak_bg_fill, v.bg_stroke, v.corner_radius, v.text_color(), accent)
        } else {
            let v = &ui.visuals().widgets.noninteractive;
            let muted = ui.visuals().weak_text_color();
            (
                v.weak_bg_fill.gamma_multiply(0.5),
                egui::Stroke::new(v.bg_stroke.width, v.bg_stroke.color.gamma_multiply(0.45)),
                v.corner_radius,
                muted,
                muted,
            )
        };
        painter.rect(rect, corner_radius, bg, bg_stroke, egui::StrokeKind::Inside);

        let font_id = egui::TextStyle::Button.resolve(ui.style());
        let galley = painter.layout_no_wrap(label.to_string(), font_id, text_color);
        let icon_width = 12.0;
        let gap = 5.0;
        let content_width = icon_width + gap + galley.size().x;
        let start_x = (rect.center().x - content_width * 0.5).max(rect.left() + 6.0);
        let icon_center = egui::pos2(start_x + icon_width * 0.5, rect.center().y);
        draw_action_icon(painter, icon_center, icon, icon_color);

        let text_pos = egui::pos2(
            start_x + icon_width + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_color);
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

impl ThrottleApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        snapshot_rx: Receiver<Snapshot>,
        cmd_tx: Sender<Command>,
        settings: Settings,
        start_hidden: bool,
    ) -> Self {
        let (device_name, windows_version) = crate::device_info::detect();
        let (tray_tx, tray_rx) = crossbeam_channel::unbounded();
        // The tray starts with the stock icon; `restyle` below recolours it
        // when the theme's accents differ from the stock ones.
        let tray = tray::create_tray(&cc.egui_ctx, tray_tx.clone());
        let ctx = cc.egui_ctx.clone();
        single_instance::on_show_request(move || {
            let _ = tray_tx.send(TrayAction::Show);
            ctx.request_repaint();
        });
        let custom_palettes = settings
            .custom_themes
            .iter()
            .map(theme::CustomTheme::to_palette)
            .collect();
        let mut app = Self {
            snapshot_rx,
            cmd_tx,
            last_snapshot: Snapshot::default(),
            selected: None,
            filter: String::new(),
            focus_filter: false,
            freeze_sort: false,
            table_interacting: false,
            table_body_rect: None,
            last_row_order: Vec::new(),
            limit_modal: None,
            finish_modal: None,
            finish_watch: None,
            finish_error: None,
            active_tab: NavTab::Processes,
            theme_category: ThemeCategory::All,
            shutdown_sent: false,
            settings,
            device_name,
            windows_version,
            accents: theme::Accents::DEFAULT,
            custom_palettes,
            import_error: None,
            first_frame: true,
            detail_plot_hint: PlotHint::default(),
            process_icons: HashMap::new(),
            process_names: HashMap::new(),
            process_visual_attempted: HashSet::new(),
            autostart: None,
            autostart_rx: spawn_autostart_check(),
            autostart_error: None,
            tray,
            tray_rx,
            tray_rules: Vec::new(),
            tray_tooltip: String::new(),
            hidden: false,
            was_minimized: false,
            start_hidden: start_hidden.then(|| Instant::now() + START_HIDDEN_WAIT),
            exiting: false,
            update_rx: update_check::spawn(APP_VERSION),
            update: None,
            update_dismissed: false,
            update_install: UpdateInstall::Idle,
        };
        app.restyle(&cc.egui_ctx);
        app
    }

    /// Apply the theme and appearance settings to `ctx`, take the accents
    /// they give and recolour the tray icon to match. Runs at startup and
    /// after every change from the Themes menu, the Customise window or an
    /// import.
    fn restyle(&mut self, ctx: &egui::Context) {
        let mut accents = theme::apply(ctx, &self.settings.theme, &self.custom_palettes);
        // Always after `theme::apply`, which resets both stock visuals.
        appearance::apply(ctx, &self.settings.appearance);
        if let Some(o) = self.settings.appearance.accents() {
            accents = o;
        }
        let icon_changed = (accents.down, accents.up) != (self.accents.down, self.accents.up);
        self.accents = accents;
        if icon_changed {
            self.refresh_tray_icon();
        }
    }

    /// Redraw the tray icon in the current accents. Best effort: a failure
    /// is logged and the old icon stays.
    fn refresh_tray_icon(&self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let result = Icon::from_rgba(tray::icon_rgba(self.accents), icon::SIZE, icon::SIZE)
            .map_err(|e| e.to_string())
            .and_then(|icon| tray.set_icon(Some(icon)).map_err(|e| e.to_string()));
        if let Err(e) = result {
            tracing::warn!("failed to recolour the tray icon: {e}");
        }
    }

    /// After a new snapshot: put the live totals in the tray tooltip and
    /// rebuild the tray menu when the rules it lists changed. Runs while
    /// hidden too, which is when the tray is what the user sees.
    fn refresh_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = &self.tray else {
            return;
        };
        let snap = &self.last_snapshot;
        let tooltip = tray::tooltip(snap);
        if tooltip != self.tray_tooltip {
            if let Err(e) = tray.set_tooltip(Some(&tooltip)) {
                tracing::warn!("failed to update the tray tooltip: {e}");
            }
            self.tray_tooltip = tooltip;
        }

        let rules = tray::rules(snap);
        if rules != self.tray_rules {
            tray.set_menu(Some(Box::new(tray::menu(&rules))));
            self.tray_rules = rules;
            ctx.request_repaint();
        }
    }

    /// Send the window level the View menu asks for.
    fn send_window_level(&self, ctx: &egui::Context) {
        let level = if self.settings.view.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }

    fn send_shutdown(&mut self) {
        if !self.shutdown_sent {
            let _ = self.cmd_tx.send(Command::Shutdown);
            self.shutdown_sent = true;
        }
    }

    /// Quit for real, even if "Close to tray" is on.
    fn exit(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        // Without a tray icon there would be no way back to a hidden window.
        if self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden = true;
        }
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        // Showing a hidden window can drop it back to the normal level.
        if self.settings.view.always_on_top {
            self.send_window_level(ctx);
        }
        self.hidden = false;
    }

    fn save_settings(&self) {
        if let Err(e) = settings::save(&self.settings) {
            tracing::warn!("failed to persist settings: {e:#}");
        }
    }

    fn set_autostart(&mut self, enabled: bool) {
        let result = if enabled {
            std::env::current_exe()
                .map_err(anyhow::Error::from)
                .and_then(|exe| autostart::enable(&exe))
        } else {
            autostart::disable()
        };
        match result {
            Ok(()) => {
                self.autostart = Some(enabled);
                self.autostart_error = None;
            }
            Err(e) => {
                tracing::warn!("failed to update the startup task: {e:#}");
                self.autostart_error = Some(format!("Could not update the startup task: {e:#}"));
            }
        }
    }

    /// The current rule for `key`, or a fresh default rule bound to that path.
    fn base_rule(&self, key: &str) -> Rule {
        self.last_snapshot
            .rules
            .get(key)
            .cloned()
            .unwrap_or_else(|| Rule {
                exe_path: key.to_string(),
                ..Rule::default()
            })
    }

    fn send_rule(&mut self, rule: Rule) {
        let _ = self.cmd_tx.send(Command::SetRule(rule.clone()));
        self.last_snapshot
            .rules
            .insert(rule.exe_path.to_lowercase(), rule);
    }

    /// Block or unblock; either switches a disabled rule back on, since the
    /// user just asked for it to do something.
    fn set_blocked(&mut self, key: &str, blocked: bool) {
        let mut rule = self.base_rule(key);
        rule.exe_path = key.to_string();
        rule.blocked = blocked;
        rule.disabled = false;
        self.send_rule(rule);
    }

    /// Switch a rule off (kept, not applied) or back on. No rule: nothing.
    fn set_rule_disabled(&mut self, key: &str, disabled: bool) {
        if let Some(rule) = self.last_snapshot.rules.get(key) {
            let mut rule = rule.clone();
            rule.disabled = disabled;
            self.send_rule(rule);
        }
    }

    fn open_limit_modal(&mut self, key: &str, name: &str, direction: Direction) {
        let existing = self.last_snapshot.rules.get(key);
        let current = existing.and_then(|r| match direction {
            Direction::Down => r.down_limit,
            Direction::Up => r.up_limit,
        });
        let (value, unit) = match current {
            Some(bps) => {
                let (v, u) = RateUnit::decompose(bps);
                // Trim trailing zeros for a clean editable number.
                let s = format!("{v:.2}");
                let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
                (s, u)
            }
            None => (String::new(), RateUnit::MBps),
        };
        self.limit_modal = Some(LimitModal {
            exe_path: key.to_string(),
            name: name.to_string(),
            direction,
            value,
            unit,
            error: None,
        });
    }

    /// Adjust the style to make sort headers look less like regular buttons.
    /// This only affects the local Ui (the Grid), not Menus or Modals.
    /// TODO: Looks ugly and could affect unrelated buttons, replace with "classes" in egui 0.37+:
    ///   https://github.com/emilk/egui/pull/8153
    ///   https://github.com/emilk/egui/blob/7ba3db/examples/styling_engine/src/main.rs
    fn sort_header_button_style(&self, ui: &mut egui::Ui, col_selected: bool) {
        let style = ui.style_mut();
        let widgets_style = &mut style.visuals.widgets;

        let transparent = egui::Color32::TRANSPARENT;
        // Use a gray-ish luminance (0.3) with variable opacity -> works for light and dark theme
        let selected = egui::Rgba::from_luminance_alpha(0.3, 0.15).into();
        let hovered = egui::Rgba::from_luminance_alpha(0.3, 0.25).into();

        widgets_style.active.weak_bg_fill = hovered; // "active" = while being clicked
        widgets_style.hovered.weak_bg_fill = hovered;
        widgets_style.inactive.weak_bg_fill = if col_selected { selected } else { transparent };

        widgets_style.active.bg_stroke = egui::Stroke::NONE;
        widgets_style.hovered.bg_stroke = egui::Stroke::NONE;
        widgets_style.inactive.bg_stroke = egui::Stroke::NONE;
    }

    /// Adjust the sort state when a header is clicked.
    fn sort_header(&mut self, ui: &mut egui::Ui, label: &str, col: SortColumn) {
        let text = egui::RichText::new(label).strong();
        let grow = egui::Atom::grow();
        let col_selected = self.settings.table.sort == col;

        let direction_text = if !col_selected {
            ""
        } else if self.settings.table.descending {
            "\u{25bc}"
        } else {
            "\u{25b2}"
        };
        // The default font is missing the arrows, use the bundled monospace font (Hack) instead
        let direction = egui::RichText::new(direction_text).monospace();

        self.sort_header_button_style(ui, col_selected);
        let button = egui::Button::new((text, grow))
            .right_text(direction)
            .min_size(ui.available_size())
            .corner_radius(0);

        if ui.add(button).clicked() {
            let table = &mut self.settings.table;
            if col_selected {
                table.descending = !table.descending;
            } else {
                table.sort = col;
                table.descending = true;
            }
            self.last_row_order.clear();
            self.save_settings();
        }
    }

    fn draw_menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("task_navigation")
            .resizable(false)
            .exact_size(NAV_PANEL_WIDTH)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(10.0);
                for tab in [
                    NavTab::Processes,
                    NavTab::Themes,
                    NavTab::View,
                    NavTab::About,
                    NavTab::More,
                ] {
                    if nav_button(ui, tab, self.active_tab == tab, self.accents.up).clicked() {
                        self.active_tab = tab;
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.add_space(6.0);
                    if nav_button(
                        ui,
                        NavTab::Settings,
                        self.active_tab == NavTab::Settings,
                        self.accents.up,
                    )
                    .clicked()
                    {
                        self.active_tab = NavTab::Settings;
                    }
                });
            });
    }

    fn draw_task_header(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        egui::Panel::top("task_summary")
            .resizable(false)
            .show(ui, |ui| {
                let bar_rect = ui.available_rect_before_wrap();
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(210.0, 44.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&self.device_name).strong().size(15.0),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&self.windows_version).weak().small(),
                                )
                                .truncate(),
                            );
                        },
                    );

                    // Centre the three live totals horizontally in the top bar.
                    let metric_col_w = 88.0;
                    let metric_gap = 16.0;
                    let group_w = metric_col_w * 3.0 + metric_gap * 2.0;
                    let target_left = bar_rect.center().x - group_w * 0.5;
                    let lead = (target_left - ui.cursor().left()).max(12.0);
                    ui.add_space(lead);

                    ui.allocate_ui_with_layout(
                        egui::vec2(group_w, 44.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = metric_gap;
                            for (title, value, colour) in [
                                (
                                    "DOWNLOAD",
                                    crate::units::humanize_rate(snap.total_down_rate),
                                    Some(self.accents.down),
                                ),
                                (
                                    "UPLOAD",
                                    crate::units::humanize_rate(snap.total_up_rate),
                                    Some(self.accents.up),
                                ),
                                ("PROCESSES", snap.processes.len().to_string(), None),
                            ] {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(metric_col_w, 36.0),
                                    egui::Layout::top_down(egui::Align::Center),
                                    |ui| {
                                        ui.label(egui::RichText::new(title).weak().small());
                                        let rt = match colour {
                                            Some(c) => egui::RichText::new(value).color(c),
                                            None => egui::RichText::new(value),
                                        };
                                        ui.label(rt);
                                    },
                                );
                            }
                        },
                    );
                });
            });
    }

    fn draw_settings_page(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.heading("Settings");
                    ui.weak("System tray and Windows startup behaviour.");
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("System tray").strong());
                    ui.add_space(4.0);
                    let mut changed = false;
                    ui.add_enabled_ui(self.tray.is_some(), |ui| {
                        changed |= ui
                            .checkbox(&mut self.settings.minimize_to_tray, "Minimise to tray")
                            .changed();
                        ui.weak("Minimising hides Throttle to the tray instead of the taskbar.");
                        ui.add_space(6.0);

                        changed |= ui
                            .checkbox(&mut self.settings.close_to_tray, "Close to tray")
                            .changed();
                        ui.weak(
                            "The X button hides Throttle to the tray. Use More > Exit to quit completely.",
                        );
                        ui.add_space(6.0);

                        changed |= ui
                            .checkbox(&mut self.settings.start_minimized, "Start minimised")
                            .changed();
                        ui.weak("Open in the tray instead of a window.");
                    })
                    .response
                    .on_disabled_hover_text("The system tray is unavailable.");
                    if changed {
                        self.save_settings();
                    }

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("Windows startup").strong());
                    ui.add_space(4.0);
                    let mut autostart = self.autostart.unwrap_or(false);
                    let toggled = ui
                        .add_enabled(
                            self.autostart.is_some(),
                            egui::Checkbox::new(&mut autostart, "Launch at startup"),
                        )
                        .changed();
                    ui.weak("Start Throttle in the tray when you sign in to Windows.");
                    if toggled {
                        self.set_autostart(autostart);
                    }
                    if let Some(e) = &self.autostart_error {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(e).color(self.accents.block));
                    }
                });
        });
    }

    fn draw_themes_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Themes");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Import theme\u{2026}").clicked() {
                        self.import_theme(&ctx);
                    }
                    if ui.button("Surprise me").clicked() {
                        self.surprise_me(&ctx);
                    }
                });
            });
            ui.weak("Pick a colour palette and customise the look of Throttle.");
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            if self.custom_palettes.is_empty() && self.theme_category == ThemeCategory::Imported {
                self.theme_category = ThemeCategory::All;
            }

            ui.columns(2, |columns| {
                // Left column: theme palette picker.
                columns[0].vertical(|ui| {
                    ui.label(egui::RichText::new("Colour palette").strong());
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let mut cats = vec![
                            (ThemeCategory::All, "All"),
                            (ThemeCategory::Editor, "Editor"),
                            (ThemeCategory::Dark, "Dark"),
                            (ThemeCategory::Light, "Light"),
                        ];
                        if !self.custom_palettes.is_empty() {
                            cats.push((ThemeCategory::Imported, "Imported"));
                        }
                        for (cat, label) in cats {
                            ui.selectable_value(&mut self.theme_category, cat, label);
                        }
                    });
                    ui.add_space(6.0);

                    egui::ScrollArea::vertical()
                        .id_salt("themes_palette_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if self.theme_category == ThemeCategory::All {
                                ui.weak("Built-in");
                                for (id, label) in theme::BUILTIN {
                                    self.theme_row(ui, id, label, None);
                                }
                                ui.add_space(8.0);
                            }

                            type InGroup = fn(&theme::Palette) -> bool;
                            let groups: [(ThemeCategory, &str, InGroup); 3] = [
                                (ThemeCategory::Editor, "Editor", |p| {
                                    p.source == theme::Source::Editor
                                }),
                                (ThemeCategory::Dark, "Dark", |p| {
                                    p.source == theme::Source::Community && p.dark
                                }),
                                (ThemeCategory::Light, "Light", |p| {
                                    p.source == theme::Source::Community && !p.dark
                                }),
                            ];
                            for (cat, title, in_group) in groups {
                                if self.theme_category == ThemeCategory::All
                                    || self.theme_category == cat
                                {
                                    ui.weak(title);
                                    for palette in theme::builtin().filter(|p| in_group(p)) {
                                        self.theme_row(
                                            ui,
                                            &palette.id,
                                            &palette.label,
                                            Some(palette),
                                        );
                                    }
                                    ui.add_space(8.0);
                                }
                            }

                            if !self.custom_palettes.is_empty()
                                && (self.theme_category == ThemeCategory::All
                                    || self.theme_category == ThemeCategory::Imported)
                            {
                                ui.weak("Imported");
                                let custom = self.custom_palettes.clone();
                                for palette in &custom {
                                    ui.horizontal(|ui| {
                                        self.theme_row(
                                            ui,
                                            &palette.id,
                                            &palette.label,
                                            Some(palette),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Remove").clicked() {
                                                    self.remove_custom_theme(&ctx, &palette.id);
                                                }
                                            },
                                        );
                                    });
                                }
                            }
                        });
                });

                // Right column: appearance customisation.
                columns[1].vertical(|ui| {
                    ui.label(egui::RichText::new("Customise").strong());
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .id_salt("themes_customise_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if appearance::customise_ui(ui, &mut self.settings.appearance) {
                                self.restyle(&ctx);
                                self.save_settings();
                            }
                        });
                });
            });
        });
    }

    /// One theme row: a swatch for palettes, then the radio label. Clicking
    /// applies the theme immediately.
    fn theme_row(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        label: &str,
        swatch: Option<&theme::Palette>,
    ) {
        let selected = self.settings.theme == id;
        let clicked = match swatch {
            Some(palette) => {
                ui.horizontal(|ui| {
                    draw_swatch(ui, palette);
                    ui.radio(selected, label).clicked()
                })
                .inner
            }
            None => ui.radio(selected, label).clicked(),
        };
        if clicked && !selected {
            self.settings.theme = id.to_string();
            self.restyle(ui.ctx());
            self.save_settings();
        }
    }

    /// Switch to a random bundled palette other than the current theme.
    fn surprise_me(&mut self, ctx: &egui::Context) {
        let others: Vec<&theme::Palette> = theme::builtin()
            .filter(|p| p.id != self.settings.theme)
            .collect();
        if others.is_empty() {
            return;
        }
        let palette = others[random_index(others.len(), time_seed())];
        self.settings.theme = palette.id.to_string();
        self.restyle(ctx);
        self.save_settings();
    }

    /// Import theme...: pick a colour theme JSON file, add it to the
    /// imported palettes and switch to it. A failure opens the error window.
    fn import_theme(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Colour theme", &["json"])
            .pick_file()
        else {
            return;
        };
        match theme::import::import(&path) {
            Ok(palette) => self.add_custom_theme(ctx, &palette),
            Err(e) => {
                tracing::warn!("failed to import {}: {e:#}", path.display());
                self.import_error = Some(format!("{e:#}"));
            }
        }
    }

    /// Store `palette` as an imported theme (replacing one with the same id)
    /// and make it the active theme.
    fn add_custom_theme(&mut self, ctx: &egui::Context, palette: &theme::Palette) {
        let mut stored = theme::CustomTheme::from(palette);
        stored.id = custom_theme_id(&stored.id);
        // Round trip through the stored form, so this session shows exactly
        // what the next start will load.
        let palette = stored.to_palette();
        self.settings.custom_themes.retain(|t| t.id != stored.id);
        self.custom_palettes.retain(|p| p.id != palette.id);
        self.settings.theme = stored.id.clone();
        self.settings.custom_themes.push(stored);
        self.custom_palettes.push(palette);
        self.import_error = None;
        self.restyle(ctx);
        self.save_settings();
    }

    /// Forget the imported theme `id`, falling back to the default theme if
    /// it was the active one.
    fn remove_custom_theme(&mut self, ctx: &egui::Context, id: &str) {
        self.settings.custom_themes.retain(|t| t.id != id);
        self.custom_palettes.retain(|p| p.id != id);
        if self.settings.theme == id {
            self.settings.theme = theme::DEFAULT_ID.to_string();
            self.restyle(ctx);
        }
        self.save_settings();
    }

    fn draw_view_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.heading("View");
                    ui.weak("Choose which table columns, plot options, and window flags are active.");
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    let mut changed = false;
                    let mut on_top_changed = false;

                    ui.columns(2, |columns| {
                        columns[0].vertical(|ui| {
                            ui.label(egui::RichText::new("Process table columns").strong());
                            ui.add_space(4.0);
                            let view = &mut self.settings.view;
                            for (show, label) in [
                                (&mut view.show_flows, "Flows"),
                                (&mut view.show_down, "Down"),
                                (&mut view.show_up, "Up"),
                                (&mut view.show_down_total, "Total down"),
                                (&mut view.show_up_total, "Total up"),
                                (&mut view.show_rule, "Rule"),
                            ] {
                                changed |= ui.checkbox(show, label).changed();
                            }
                            ui.add_space(4.0);
                            ui.weak("The Process column is always shown.");
                        });

                        columns[1].vertical(|ui| {
                            ui.label(egui::RichText::new("Window & filter").strong());
                            ui.add_space(4.0);
                            on_top_changed = ui
                                .checkbox(&mut self.settings.view.always_on_top, "Always on top")
                                .changed();
                            changed |= on_top_changed;
                            changed |= ui
                                .checkbox(&mut self.settings.view.show_filter, "Show filter box")
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.settings.table.active_only,
                                    "Active processes only",
                                )
                                .changed();

                            ui.add_space(12.0);
                            ui.label(egui::RichText::new("History plot").strong());
                            ui.add_space(4.0);
                            changed |= ui
                                .checkbox(&mut self.settings.view.plot_fill, "Filled area")
                                .changed();
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Line width");
                                for (width, label) in LINE_WIDTH_CHOICES {
                                    changed |= ui
                                        .radio_value(
                                            &mut self.settings.view.plot_line_width,
                                            width,
                                            label,
                                        )
                                        .changed();
                                }
                            });
                            ui.add_space(6.0);
                            if ui.button("Reset plot zoom").clicked() {
                                plot::reset_view(&ctx, "detail_plot");
                            }
                        });
                    });

                    if on_top_changed {
                        self.send_window_level(&ctx);
                    }
                    if changed {
                        self.save_settings();
                    }
                });
        });
    }

    /// Right click menu for the process history plot.
    fn plot_context_menu(&mut self, response: &egui::Response, id: &'static str) {
        response.context_menu(|ui| {
            if ui.button("Reset view").clicked() {
                plot::reset_view(ui.ctx(), id);
                ui.close();
            }
            ui.separator();
            if plot_options(ui, &mut self.settings.view) {
                self.save_settings();
            }
        });
    }

    /// The "Import failed" window, shown while `import_error` is set.
    fn draw_import_error(&mut self, ctx: &egui::Context) {
        let Some(message) = &self.import_error else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("Import failed")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("The colour theme could not be imported.");
                ui.label(egui::RichText::new(message).color(self.accents.block));
                ui.add_space(4.0);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        if close || !open {
            self.import_error = None;
        }
    }

    fn draw_update_banner(&mut self, ui: &mut egui::Ui) {
        if self.update_dismissed {
            return;
        }
        let Some(update) = self.update.clone() else {
            return;
        };

        // Poll a running install; on success relaunch the new build and quit.
        if let UpdateInstall::Running(rx) = &self.update_install
            && let Ok(result) = rx.try_recv()
        {
            let relaunched = result.and_then(|exe| {
                std::process::Command::new(&exe)
                    .args(["--wait-pid", &std::process::id().to_string()])
                    .spawn()
                    .map_err(|e| format!("could not start the new version: {e}"))
            });
            self.update_install = match relaunched {
                Ok(_) => {
                    self.send_shutdown();
                    self.exit(ui.ctx());
                    UpdateInstall::Idle
                }
                Err(e) => {
                    tracing::error!("update failed: {e}");
                    UpdateInstall::Failed(e)
                }
            };
        }

        let release_page = if update.url.is_empty() {
            format!("{REPO_URL}/releases/latest")
        } else {
            update.url.clone()
        };

        egui::Panel::top("update_banner").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Throttle v{} is available (you have v{APP_VERSION}).",
                        update.version
                    ))
                    .strong(),
                );
                if let UpdateInstall::Running(_) = self.update_install {
                    ui.spinner();
                    ui.label("Downloading update\u{2026}");
                    return;
                }
                if let UpdateInstall::Failed(e) = &self.update_install {
                    ui.label(
                        egui::RichText::new(format!("Update failed: {e}"))
                            .color(self.accents.block),
                    );
                }
                match &update.asset_url {
                    Some(asset_url) => {
                        if ui.button("Update and restart").clicked() {
                            let (tx, rx) = crossbeam_channel::bounded(1);
                            let asset_url = asset_url.clone();
                            std::thread::spawn(move || {
                                let result =
                                    update_check::install(&asset_url).map_err(|e| format!("{e:#}"));
                                let _ = tx.send(result);
                            });
                            self.update_install = UpdateInstall::Running(rx);
                        }
                        if ui.button("Release notes").clicked() {
                            open_url(ui.ctx(), &release_page);
                        }
                    }
                    None => {
                        if ui.button("Download").clicked() {
                            open_url(ui.ctx(), &release_page);
                        }
                    }
                }
                if ui.button("Dismiss").clicked() {
                    self.update_dismissed = true;
                }
            });
        });
    }

    fn draw_about_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.heading("About Throttle");
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(format!("v{APP_VERSION}")).strong());
                    });
                    ui.label(env!("CARGO_PKG_DESCRIPTION"));
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    egui::Grid::new("about_grid")
                        .num_columns(2)
                        .min_col_width(110.0)
                        .spacing([24.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Packet driver");
                            ui.label(format!("WinDivert {WINDIVERT_VERSION}"));
                            ui.end_row();
                            ui.label("UI toolkit");
                            ui.label("egui / eframe");
                            ui.end_row();
                            ui.label("License");
                            ui.label(env!("CARGO_PKG_LICENSE"));
                            ui.end_row();
                            ui.label("Device");
                            ui.label(format!("{} ({})", self.device_name, self.windows_version));
                            ui.end_row();
                            ui.label("Data folder");
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(rules::config_dir().display().to_string())
                                        .weak()
                                        .small(),
                                );
                                if ui.small_button("Open").clicked() {
                                    open_path(&rules::config_dir());
                                }
                            });
                            ui.end_row();
                        });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("Updates & Links").strong());
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let update_label = match &self.update {
                            Some(update) => format!("Update available: v{}\u{2026}", update.version),
                            None => "Check for updates\u{2026}".to_string(),
                        };
                        if ui.button(update_label).clicked() {
                            open_url(&ctx, &format!("{REPO_URL}/releases/latest"));
                        }
                        if ui.button("Documentation").clicked() {
                            open_url(&ctx, &format!("{REPO_URL}#readme"));
                        }
                        if ui.button("GitHub").clicked() {
                            open_url(&ctx, REPO_URL);
                        }
                        if ui.button("Releases").clicked() {
                            open_url(&ctx, &format!("{REPO_URL}/releases"));
                        }
                        if ui.button("Report issue").clicked() {
                            open_url(&ctx, &format!("{REPO_URL}/issues/new"));
                        }
                        if ui.button("View license").clicked() {
                            open_url(&ctx, &format!("{REPO_URL}/blob/main/LICENSE"));
                        }
                        if ui.button("Third party notices").clicked() {
                            open_url(&ctx, &format!("{REPO_URL}/blob/main/THIRD_PARTY_NOTICES.md"));
                        }
                    });
                });
        });
    }

    fn draw_more_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.heading("More");
                    ui.weak("Import themes, inspect configuration and log files, or quit Throttle.");
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    if more_action_row(
                        ui,
                        "Import theme",
                        "Load a colour theme JSON file and apply it immediately.",
                        "Import theme\u{2026}",
                        None,
                    ) {
                        self.import_theme(&ctx);
                    }

                    let rules_path = rules::rules_path().display().to_string();
                    if more_action_row(ui, "Rules file", &rules_path, "Open rules file", None) {
                        open_path(&rules::rules_path());
                    }

                    let log_file = rules::config_dir().join("throttle.log");
                    let log_path = log_file.display().to_string();
                    if more_action_row(ui, "Log file", &log_path, "Open log file", None) {
                        open_path(&log_file);
                    }

                    let data_dir = rules::config_dir().display().to_string();
                    if more_action_row(ui, "Data folder", &data_dir, "Open data folder", None) {
                        open_path(&rules::config_dir());
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(8.0);

                    if more_action_row(
                        ui,
                        "Exit Throttle",
                        "Stop the packet driver and quit completely, even if Close to tray is enabled.",
                        "Exit",
                        Some(self.accents.block),
                    ) {
                        self.exit(&ctx);
                    }
                });
        });
    }

    /// Monospace `text` when the Customise window asks for monospace numbers.
    fn numeric(&self, text: egui::RichText) -> egui::RichText {
        if self.settings.appearance.numbers_monospace {
            text.monospace()
        } else {
            text
        }
    }

    fn draw_detail_panel(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        // Always visible; shows a hint until a process is selected.
        let stats = self
            .selected
            .as_ref()
            .and_then(|key| snap.processes.get(key).cloned());

        egui::Panel::right("detail_panel")
            .resizable(true)
            .default_size(self.settings.panels.detail_width.unwrap_or(DETAIL_PANEL_WIDTH))
            .min_size(260.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                let Some(stats) = stats else {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Select a process to see details")
                                .weak()
                                .italics(),
                        );
                    });
                    return;
                };
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let key = stats.exe_path.clone();
                        let shapable = is_shapable(&key);
                        let existing_rule = snap.rules.get(&key).cloned();
                        self.draw_detail_header(ui, &stats);
                        ui.separator();

                        egui::Grid::new("detail_grid")
                            .num_columns(2)
                            .show(ui, |ui| {
                                ui.label("PID");
                                ui.label(stats.pid.to_string());
                                ui.end_row();
                                ui.label("Flows");
                                ui.label(stats.flow_count.to_string());
                                ui.end_row();
                                ui.label("Download");
                                ui.label(
                                    egui::RichText::new(humanize_rate(stats.down_rate))
                                        .color(self.accents.down),
                                );
                                ui.end_row();
                                ui.label("Upload");
                                ui.label(
                                    egui::RichText::new(humanize_rate(stats.up_rate))
                                        .color(self.accents.up),
                                );
                                ui.end_row();
                                ui.label("Total down");
                                ui.label(humanize_bytes(stats.down_total));
                                ui.end_row();
                                ui.label("Total up");
                                ui.label(humanize_bytes(stats.up_total));
                                ui.end_row();
                                ui.label("Rule");
                                ui.label(rule_summary(existing_rule.as_ref()));
                                ui.end_row();
                            });

                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("History (per second)");
                            // Truncated: a side panel grows to fit its content, and
                            // the hint must not widen it whenever the plot is hovered.
                            if let Some(text) = self.detail_plot_hint.text() {
                                ui.add(egui::Label::new(egui::RichText::new(text).weak()).truncate());
                            }
                        });

                        let down: Vec<f64> = stats.down_history.iter().map(|&v| v as f64).collect();
                        let up: Vec<f64> = stats.up_history.iter().map(|&v| v as f64).collect();
                        let plot = plot::rate_plot("detail_plot")
                            .height(96.0)
                            .show(ui, |pui| {
                                let view = &self.settings.view;
                                pui.line(plot::plot_line(view, "Down", &down, self.accents.down));
                                pui.line(plot::plot_line(view, "Up", &up, self.accents.up));
                                plot::plot_navigation(pui);
                                pui.auto_bounds()
                            });
                        self.detail_plot_hint = PlotHint::from(&plot);
                        self.plot_context_menu(&plot.response, "detail_plot");

                        ui.add_space(6.0);
                        ui.columns(2, |columns| {
                            let down_width = columns[0].available_width();
                            let down_resp = detail_action_button(
                                &mut columns[0],
                                down_width,
                                "Set download limit",
                                ActionButtonIcon::Download,
                                self.accents.down,
                                shapable,
                            );
                            if shapable && down_resp.clicked() {
                                self.open_limit_modal(&key, &stats.name, Direction::Down);
                            } else if !shapable {
                                down_resp.on_hover_text("Unattributed traffic cannot be limited");
                            }

                            let up_width = columns[1].available_width();
                            let up_resp = detail_action_button(
                                &mut columns[1],
                                up_width,
                                "Set upload limit",
                                ActionButtonIcon::Upload,
                                self.accents.up,
                                shapable,
                            );
                            if shapable && up_resp.clicked() {
                                self.open_limit_modal(&key, &stats.name, Direction::Up);
                            } else if !shapable {
                                up_resp.on_hover_text("Unattributed traffic cannot be limited");
                            }
                        });

                        ui.add_space(6.0);
                        let has_rule = shapable && existing_rule.is_some();
                        let is_disabled = existing_rule.as_ref().is_some_and(|r| r.disabled);
                        let warn_color = ui.visuals().warn_fg_color;
                        ui.columns(2, |columns| {
                            let toggle_width = columns[0].available_width();
                            let (toggle_label, toggle_icon, toggle_accent) = if is_disabled {
                                ("Enable rule", ActionButtonIcon::EnableRule, self.accents.down)
                            } else {
                                ("Disable rule", ActionButtonIcon::DisableRule, warn_color)
                            };
                            let toggle_resp = detail_action_button(
                                &mut columns[0],
                                toggle_width,
                                toggle_label,
                                toggle_icon,
                                toggle_accent,
                                has_rule,
                            );
                            if has_rule && toggle_resp.clicked() {
                                self.set_rule_disabled(&key, !is_disabled);
                            } else if !has_rule {
                                toggle_resp.on_hover_text("No rule configured for this process");
                            }

                            let remove_width = columns[1].available_width();
                            let remove_resp = detail_action_button(
                                &mut columns[1],
                                remove_width,
                                "Remove rule",
                                ActionButtonIcon::RemoveRule,
                                self.accents.block,
                                has_rule,
                            );
                            if has_rule && remove_resp.clicked() {
                                let _ = self.cmd_tx.send(Command::RemoveRule(key.clone()));
                                self.last_snapshot.rules.remove(&key);
                            } else if !has_rule {
                                remove_resp.on_hover_text("No rule configured for this process");
                            }
                        });
                    });
            });
    }

    /// Process name and path, with a folder button on the right that opens
    /// the executable's folder. The button is as tall as the two text lines.
    fn draw_detail_header(&self, ui: &mut egui::Ui, stats: &ProcessStats) {
        let folder = std::path::Path::new(&stats.exe_path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.is_dir());
        ui.horizontal(|ui| {
            let button_width = if folder.is_some() {
                FOLDER_BUTTON_WIDTH
            } else {
                0.0
            };
            let text_width = (ui.available_width() - button_width).max(0.0);
            let text = ui
                .allocate_ui_with_layout(
                    egui::vec2(text_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(text_width);
                        ui.heading(&stats.name);
                        ui.label(egui::RichText::new(&stats.exe_path).weak().small());
                    },
                )
                .response
                .rect;
            if let Some(folder) = folder {
                let side = text.height().clamp(24.0, FOLDER_BUTTON_WIDTH);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let response =
                        folder_button(ui, side).on_hover_text(format!("Open {}", folder.display()));
                    if response.clicked() {
                        open_path(folder);
                    }
                });
            }
        });
    }

    fn cache_process_visual(&mut self, ctx: &egui::Context, key: &str, path: &str) {
        if !self.process_visual_attempted.insert(key.to_string()) {
            return;
        }
        if let Some(visual) = crate::process_visual::load(path) {
            self.process_names.insert(key.to_string(), visual.name);
            let image = egui::ColorImage::new([16, 16], visual.pixels);
            let texture = ctx.load_texture(
                format!("process-icon-{key}"),
                image,
                egui::TextureOptions::LINEAR,
            );
            self.process_icons.insert(key.to_string(), texture);
        }
    }

    fn draw_table(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let ctx = ui.ctx().clone();
        for (key, stats) in &snap.processes {
            self.cache_process_visual(&ctx, key, &stats.exe_path);
        }
        let filter_term = self.filter.trim().to_lowercase();

        // Owned, sorted list of (lowercase key, stats). The key is used for all
        // rule commands per the shared contract.
        let total = snap.processes.len();
        let mut rows: Vec<(String, ProcessStats)> = snap
            .processes
            .iter()
            .filter(|(key, v)| {
                matches_filter(v, &self.filter)
                    || self
                        .process_names
                        .get(*key)
                        .is_some_and(|name| name.to_lowercase().contains(&filter_term))
            })
            .filter(|(_, v)| !self.settings.table.active_only || is_active(v))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let columns = visible_columns(&self.settings.view);
        // A hidden column cannot be clicked to change the order, so fall back
        // to sorting by name.
        if !columns
            .iter()
            .any(|c| c.sort() == Some(self.settings.table.sort))
        {
            self.settings.table.sort = SortColumn::Name;
            self.settings.table.descending = false;
            self.save_settings();
        }

        let sort_column = self.settings.table.sort;
        let sort_desc = self.settings.table.descending;
        rows.sort_by(|a, b| {
            let (a, b) = (&a.1, &b.1);
            let ord = match sort_column {
                SortColumn::Name => self
                    .process_names
                    .get(&a.exe_path)
                    .unwrap_or(&a.name)
                    .to_lowercase()
                    .cmp(
                        &self
                            .process_names
                            .get(&b.exe_path)
                            .unwrap_or(&b.name)
                            .to_lowercase(),
                    ),
                SortColumn::Flows => a.flow_count.cmp(&b.flow_count),
                SortColumn::Down => a.down_rate.cmp(&b.down_rate),
                SortColumn::Up => a.up_rate.cmp(&b.up_rate),
                SortColumn::DownTotal => a.down_total.cmp(&b.down_total),
                SortColumn::UpTotal => a.up_total.cmp(&b.up_total),
            };
            if sort_desc { ord.reverse() } else { ord }
        });

        let body_hovered = self
            .table_body_rect
            .is_some_and(|r| ctx.rect_contains_pointer(ui.layer_id(), r));
        let is_frozen = self.freeze_sort || self.table_interacting || body_hovered;
        if is_frozen && !self.last_row_order.is_empty() {
            apply_frozen_order(&mut rows, &self.last_row_order);
        }
        self.last_row_order = rows.iter().map(|(k, _)| k.clone()).collect();

        let row_height = self.settings.appearance.density.row_height();

        egui::CentralPanel::default().show(ui, |ui| {
            if self.settings.view.show_filter {
                self.draw_filter_row(ui, rows.len(), total, is_frozen);
            }

            let mut body_area = ui.available_rect_before_wrap();
            body_area.min.y = (body_area.min.y + row_height).min(body_area.max.y);
            self.table_body_rect = Some(body_area);

            // Saved widths are only usable as a full set: with any column
            // left to auto size, the table's sizing pass resizes every column
            // to its content and the saved widths would be lost anyway.
            let saved = &self.settings.table.widths;
            let restore = columns.iter().all(|c| saved.contains_key(c.id()));
            let last = columns.len() - 1;
            let mut table = egui_extras::TableBuilder::new(ui)
                .resizable(true)
                .auto_shrink(false)
                .striped(self.settings.appearance.stripes)
                .sense(egui::Sense::CLICK | egui::Sense::HOVER)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for (i, column) in columns.iter().enumerate() {
                table = table.column(if i == last {
                    // The last visible column fills the remaining table width.
                    egui_extras::Column::remainder().at_least(68.)
                } else if restore {
                    match column {
                        TableColumn::Name => {
                            egui_extras::Column::initial(saved[column.id()]).at_least(110.)
                        }
                        TableColumn::Flows => {
                            egui_extras::Column::initial(saved[column.id()]).at_least(42.)
                        }
                        _ => egui_extras::Column::initial(saved[column.id()]).at_least(60.),
                    }
                } else {
                    match column {
                        TableColumn::Name => egui_extras::Column::initial(160.).at_least(110.),
                        TableColumn::Flows => egui_extras::Column::initial(48.).at_least(42.),
                        TableColumn::Down | TableColumn::Up => {
                            egui_extras::Column::initial(78.).at_least(68.)
                        }
                        TableColumn::DownTotal | TableColumn::UpTotal => {
                            egui_extras::Column::initial(78.).at_least(68.)
                        }
                        TableColumn::Rule => egui_extras::Column::remainder().at_least(68.),
                    }
                });
            }
            // Column widths as laid out this frame, from the header cells. The
            // table sizes auto columns in a sizing pass of its own child ui,
            // where the widths are provisional, so the cells report that too.
            let mut widths: Vec<f32> = Vec::with_capacity(columns.len());
            let mut sizing_pass = false;
            let mut any_row_hovered = false;
            let mut any_menu_open = false;
            table
                .header(row_height, |mut row| {
                    for &column in &columns {
                        match column.sort() {
                            Some(sort_column) => {
                                row.col(|ui| {
                                    sizing_pass |= ui.is_sizing_pass();
                                    widths.push(ui.max_rect().width());
                                    self.sort_header(ui, column.label(), sort_column);
                                });
                            }
                            None => {
                                row.col(|ui| {
                                    sizing_pass |= ui.is_sizing_pass();
                                    widths.push(ui.max_rect().width());
                                    ui.label(egui::RichText::new(column.label()).strong());
                                });
                            }
                        }
                    }
                })
                .body(|body| {
                    body.rows(row_height, rows.len(), |row| {
                        let (key, stats) = rows.get(row.index()).expect("row index in bounds");

                        let resp = self.draw_table_row(row, key, stats, snap, &columns);
                        any_row_hovered |= resp.hovered();
                        if resp.clicked() || resp.secondary_clicked() {
                            self.selected = Some(key.clone());
                        }
                        any_menu_open |= self.row_context_menu(&resp, key, &stats.name);
                    });
                });
            self.table_interacting = any_row_hovered || any_menu_open;
            // Not during a sizing pass nor while a drag may be under way.
            if !sizing_pass && !ui.input(|i| i.pointer.any_down()) {
                self.remember_widths(&columns, &widths);
            }
        });
    }

    /// The filter box above the table, with the match count and a clear
    /// button once something is typed. Ctrl+F focuses it, Escape clears it.
    fn draw_filter_row(&mut self, ui: &mut egui::Ui, shown: usize, total: usize, is_frozen: bool) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // The text edit drops focus and swallows Escape itself, so the
            // key is read before it runs.
            let id = ui.make_persistent_id("process_filter");
            let escape =
                ui.memory(|m| m.has_focus(id)) && ui.input(|i| i.key_pressed(egui::Key::Escape));
            if escape {
                self.filter.clear();
                self.last_row_order.clear();
            }
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .id(id)
                    .hint_text("Filter processes (Ctrl+F)")
                    .margin(egui::Margin::symmetric(8, 5))
                    .desired_width(200.0),
            );
            if response.changed() {
                self.last_row_order.clear();
            }
            if self.focus_filter {
                self.focus_filter = false;
                response.request_focus();
            }
            if !self.filter.is_empty() && ui.small_button("Clear").clicked() {
                self.filter.clear();
                self.last_row_order.clear();
            }
            // Framed in every state: an unframed idle chip grows by its
            // stroke on hover and shifts the row by a pixel.
            let active = self.settings.table.active_only;
            if ui
                .add(egui::Button::selectable(active, "Active").frame_when_inactive(true))
                .on_hover_text("Only processes moving data right now")
                .clicked()
            {
                self.settings.table.active_only = !active;
                self.last_row_order.clear();
                self.save_settings();
            }
            let freeze_resp = ui
                .add(
                    egui::Button::selectable(self.freeze_sort, "Freeze order")
                        .frame_when_inactive(true),
                )
                .on_hover_text(
                    "Pin row order so fluctuating speeds don't move rows while clicking (also pauses automatically while hovering over the table)",
                );
            if freeze_resp.clicked() {
                self.freeze_sort = !self.freeze_sort;
                if !self.freeze_sort {
                    self.last_row_order.clear();
                }
            }
            if is_frozen && !self.freeze_sort {
                ui.weak("Order paused");
            }
            if shown != total {
                ui.weak(format!("{shown} of {total}"));
            }
        });
        ui.add_space(2.0);
    }

    /// Keep the sizes of the two resizable panels in the settings, once a
    /// drag has ended and only when one of them moved by more than a hair.
    fn remember_panels(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let size = |id: &str| {
            egui::containers::panel::PanelState::load(ctx, egui::Id::new(id)).map(|s| s.size())
        };
        let plot_height = size("top_panel").map(|s| s.y);
        let detail_width = size("detail_panel").map(|s| s.x);
        let mut changed = false;
        for (saved, seen) in [
            (&mut self.settings.panels.plot_height, plot_height),
            (&mut self.settings.panels.detail_width, detail_width),
        ] {
            if let Some(v) = seen.and_then(|seen| settle(*saved, seen)) {
                *saved = Some(v);
                changed = true;
            }
        }
        if changed {
            self.save_settings();
        }
    }

    /// Keep the table's column widths in the settings. Only widths that
    /// moved by more than a hair are written, so a drag ends in one save.
    /// The last column takes whatever is left, so it follows every window
    /// resize; it is recorded but never a reason to write the file.
    fn remember_widths(&mut self, columns: &[TableColumn], widths: &[f32]) {
        if widths.len() != columns.len() {
            return;
        }
        let saved = &mut self.settings.table.widths;
        let mut changed = false;
        let last = columns.len() - 1;
        for (i, (column, &width)) in columns.iter().zip(widths).enumerate() {
            if let Some(width) = settle(saved.get(column.id()).copied(), width) {
                let first_time = saved.insert(column.id().to_string(), width).is_none();
                changed |= i != last || first_time;
            }
        }
        if changed {
            self.save_settings();
        }
    }

    fn draw_table_row(
        &mut self,
        mut row: egui_extras::TableRow,
        key: &String,
        stats: &ProcessStats,
        snap: &Snapshot,
        columns: &[TableColumn],
    ) -> egui::Response {
        let selected = self.selected.as_deref() == Some(key.as_str());

        row.set_selected(selected);
        for &column in columns {
            let content = match column {
                TableColumn::Name => egui::RichText::new(&stats.name),
                TableColumn::Flows => egui::RichText::new(stats.flow_count.to_string()),
                TableColumn::Down => self.numeric(
                    egui::RichText::new(humanize_rate(stats.down_rate)).color(self.accents.down),
                ),
                TableColumn::Up => self.numeric(
                    egui::RichText::new(humanize_rate(stats.up_rate)).color(self.accents.up),
                ),
                TableColumn::DownTotal => {
                    self.numeric(egui::RichText::new(humanize_bytes(stats.down_total)))
                }
                TableColumn::UpTotal => {
                    self.numeric(egui::RichText::new(humanize_bytes(stats.up_total)))
                }
                TableColumn::Rule => {
                    let rule = snap.rules.get(key);
                    let summary = rule_summary(rule);
                    if rule.is_some_and(|r| r.disabled) {
                        egui::RichText::new(summary).weak()
                    } else if rule.is_some_and(|r| r.blocked) {
                        egui::RichText::new(summary)
                            .color(self.accents.block)
                            .strong()
                    } else {
                        egui::RichText::new(summary)
                    }
                }
            };
            row.col(|ui| {
                if column == TableColumn::Name {
                    ui.horizontal(|ui| {
                        if let Some(texture) = self.process_icons.get(key) {
                            ui.add(
                                egui::Image::new((texture.id(), egui::vec2(16.0, 16.0)))
                                    .fit_to_exact_size(egui::vec2(16.0, 16.0)),
                            );
                        }
                        let name = self.process_names.get(key).unwrap_or(&stats.name);
                        egui::Label::new(egui::RichText::new(name))
                            .wrap_mode(egui::TextWrapMode::Truncate)
                            .selectable(false)
                            .ui(ui);
                    });
                } else {
                    egui::Label::new(content)
                        .wrap_mode(egui::TextWrapMode::Truncate)
                        .selectable(false)
                        .ui(ui);
                }
            });
        }

        row.response()
    }

    fn row_context_menu(&mut self, resp: &egui::Response, key: &str, name: &str) -> bool {
        let mut is_open = false;
        resp.context_menu(|ui| {
            is_open = true;
            ui.spacing_mut().button_padding.x += 6.0;
            // The "Unknown" row is not a process but the traffic we failed to
            // attribute, so it gets no rule actions.
            if !is_shapable(key) {
                ui.label(
                    egui::RichText::new("Unattributed traffic cannot be limited")
                        .weak()
                        .italics(),
                );
                return;
            }
            // System is shapable, but covers more than people expect.
            if is_system(key) {
                ui.label(
                    egui::RichText::new(
                        "Kernel traffic: includes VPN tunnels, network shares and Windows Update",
                    )
                    .weak()
                    .small(),
                );
                ui.separator();
            }
            if ui.button("Set download limit\u{2026}").clicked() {
                self.open_limit_modal(key, name, Direction::Down);
                ui.close();
            }
            if ui.button("Set upload limit\u{2026}").clicked() {
                self.open_limit_modal(key, name, Direction::Up);
                ui.close();
            }
            ui.separator();
            let blocked = self
                .last_snapshot
                .rules
                .get(key)
                .map(|r| r.blocked)
                .unwrap_or(false);
            if blocked {
                if ui.button("Unblock").clicked() {
                    self.set_blocked(key, false);
                    ui.close();
                }
            } else if ui.button("Block").clicked() {
                self.set_blocked(key, true);
                ui.close();
            }
            ui.separator();
            if self
                .finish_watch
                .as_ref()
                .is_some_and(|w| w.exe_path == key)
            {
                if ui.button("Edit power action\u{2026}").clicked() {
                    self.open_finish_modal(key, name);
                    ui.close();
                }
                if ui.button("Cancel power action").clicked() {
                    self.finish_watch = None;
                    ui.close();
                }
            } else if ui.button("When transfer finishes\u{2026}").clicked() {
                self.open_finish_modal(key, name);
                ui.close();
            }
            ui.separator();
            if let Some(rule) = self.last_snapshot.rules.get(key) {
                let (label, disable) = if rule.disabled {
                    ("Enable rule", false)
                } else {
                    ("Disable rule", true)
                };
                if ui.button(label).clicked() {
                    self.set_rule_disabled(key, disable);
                    ui.close();
                }
            }
            if ui.button("Remove rule").clicked() {
                let _ = self.cmd_tx.send(Command::RemoveRule(key.to_string()));
                self.last_snapshot.rules.remove(key);
                ui.close();
            }
        });
        is_open
    }

    /// Open the dialog for `key`, filled in from the watch already running
    /// on that process if there is one.
    fn open_finish_modal(&mut self, key: &str, name: &str) {
        let mut modal = FinishModal {
            exe_path: key.to_string(),
            name: name.to_string(),
            action: PowerAction::Shutdown,
            transfer: Transfer::Download,
            threshold: "100".to_string(),
            unit: RateUnit::KBps,
            quiet_mins: 5,
            force: false,
            error: None,
        };
        if let Some(watch) = self.finish_watch.as_ref().filter(|w| w.exe_path == key) {
            let config = &watch.config;
            let (value, unit) = RateUnit::decompose(config.threshold);
            let value = format!("{value:.2}");
            modal.threshold = value
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string();
            modal.unit = unit;
            modal.action = config.action;
            modal.transfer = config.transfer;
            modal.quiet_mins = (config.quiet.as_secs() / 60) as u32;
            modal.force = config.force;
        }
        self.finish_modal = Some(modal);
    }

    /// The "When transfer finishes" window: pick the action and what counts
    /// as finished, then start the watch.
    fn draw_finish_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.finish_modal.take() else {
            return;
        };

        let mut open = true;
        let mut start = false;
        let mut cancel = false;

        egui::Window::new("When transfer finishes")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Process: {}", modal.name));
                    pill(ui, "Experimental").on_hover_text(
                        "New and lightly tested. A long connection outage can look like a \
                         finished transfer.",
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Action");
                    egui::ComboBox::from_id_salt("finish-action")
                        .selected_text(modal.action.label())
                        .show_ui(ui, |ui| {
                            steady_rows(ui);
                            for a in PowerAction::ALL {
                                ui.selectable_value(&mut modal.action, a, a.label());
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Watch");
                    egui::ComboBox::from_id_salt("finish-transfer")
                        .selected_text(modal.transfer.label())
                        .show_ui(ui, |ui| {
                            steady_rows(ui);
                            for t in Transfer::ALL {
                                ui.selectable_value(&mut modal.transfer, t, t.label());
                            }
                        })
                        .response
                        .on_hover_text(
                            "Upload never goes quiet for a client that keeps seeding, so the \
                             action would never run.",
                        );
                });
                ui.horizontal(|ui| {
                    ui.label("Finished when it stays below");
                    let spacing = ui.spacing();
                    let button_height = spacing.interact_size.y.max(
                        ui.text_style_height(&egui::TextStyle::Button)
                            + 2.0 * spacing.button_padding.y,
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut modal.threshold)
                            .desired_width(60.0)
                            .min_size(egui::vec2(0.0, button_height))
                            .vertical_align(egui::Align::Center),
                    );
                    if resp.changed() {
                        modal.threshold = numeric_input(&modal.threshold);
                    }
                    egui::ComboBox::from_id_salt("finish-unit")
                        .selected_text(modal.unit.label())
                        .show_ui(ui, |ui| {
                            steady_rows(ui);
                            for u in RateUnit::ALL {
                                ui.selectable_value(&mut modal.unit, u, u.label());
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("for");
                    ui.add(egui::DragValue::new(&mut modal.quiet_mins).range(1..=240));
                    ui.label(if modal.quiet_mins == 1 {
                        "minute"
                    } else {
                        "minutes"
                    });
                });
                if modal.action == PowerAction::Shutdown {
                    ui.checkbox(&mut modal.force, "Force apps to close")
                        .on_hover_text(
                            "Without this, an app with unsaved work can hold the shutdown up. \
                             With it, that work is lost.",
                        );
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Watching starts once the process has stayed above that rate for \
                         {} seconds. The bar at the top shows the time left and a Cancel \
                         button, and Throttle comes back on screen near the end.",
                        finish_watch::ARM_SAMPLES
                    ))
                    .weak()
                    .small(),
                );
                if let Some(other) = self
                    .finish_watch
                    .as_ref()
                    .filter(|w| w.exe_path != modal.exe_path)
                {
                    ui.label(
                        egui::RichText::new(format!("Replaces the watch on {}.", other.name))
                            .weak()
                            .small(),
                    );
                }
                if let Some(err) = &modal.error {
                    ui.colored_label(self.accents.block, err);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let editing = self
                        .finish_watch
                        .as_ref()
                        .is_some_and(|w| w.exe_path == modal.exe_path);
                    if ui
                        .button(if editing { "Update" } else { "Start" })
                        .clicked()
                    {
                        start = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel || !open {
            return; // modal dropped
        }

        if start {
            let typed = modal.threshold.trim().replace(',', ".");
            let threshold = typed
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| (v * modal.unit.multiplier()) as u64)
                // Zero would make every sample count as downloading.
                .filter(|&bps| bps > 0);
            let Some(threshold) = threshold else {
                modal.error = Some("Enter a rate above zero, e.g. 100".to_string());
                self.finish_modal = Some(modal);
                return;
            };
            self.finish_error = None;
            let config = finish_watch::Config {
                transfer: modal.transfer,
                threshold,
                quiet: Duration::from_secs(u64::from(modal.quiet_mins) * 60),
                action: modal.action,
                force: modal.force,
            };
            match &mut self.finish_watch {
                Some(watch) if watch.exe_path == modal.exe_path => watch.reconfigure(config),
                _ => {
                    self.finish_watch = Some(FinishWatch::new(modal.exe_path, modal.name, config));
                }
            }
            return; // done, modal closes
        }

        self.finish_modal = Some(modal);
    }

    /// A banner while a "When transfer finishes" watch runs (or its action
    /// failed): what it waits for, where it is, and a way to cancel it.
    fn draw_finish_banner(&mut self, ui: &mut egui::Ui) {
        if self.finish_watch.is_none() && self.finish_error.is_none() {
            return;
        }
        let now = Instant::now();
        let mut cancel = false;
        let mut dismiss = false;
        let mut edit = false;
        egui::Panel::top("finish_banner").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(e) = &self.finish_error {
                    ui.label(
                        egui::RichText::new(format!("Power action failed: {e}"))
                            .color(self.accents.block),
                    );
                    dismiss = ui.button("Dismiss").clicked();
                    return;
                }
                let Some(watch) = &self.finish_watch else {
                    return;
                };
                let text = egui::RichText::new(format!(
                    "{} when {} finishes {}: {}",
                    watch.config.action.label(),
                    watch.name,
                    watch.config.transfer.gerund(),
                    watch.status(now)
                ))
                .strong();
                let counting = watch.countdown_left(now).is_some();
                ui.label(if counting {
                    text.color(self.accents.block)
                } else {
                    text
                });
                ui.weak(format!(
                    "(below {} for {} min)",
                    humanize_rate(watch.config.threshold),
                    watch.config.quiet.as_secs() / 60
                ));
                edit = ui.button("Edit").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if edit && let Some(watch) = &self.finish_watch {
            let (key, name) = (watch.exe_path.clone(), watch.name.clone());
            self.open_finish_modal(&key, &name);
        }
        if dismiss {
            self.finish_error = None;
        }
        if cancel {
            self.finish_watch = None;
        }
    }

    /// The countdown ran out: run the action. A shutdown also quits Throttle
    /// the normal way, so the rules are saved; after sleep or hibernate the
    /// app simply carries on with the watch gone.
    fn fire_finish_watch(&mut self, ctx: &egui::Context) {
        let Some(watch) = self.finish_watch.take() else {
            return;
        };
        match finish_watch::run(watch.config.action, watch.config.force) {
            Ok(()) => {
                if watch.config.action == PowerAction::Shutdown {
                    self.send_shutdown();
                    self.exit(ctx);
                }
            }
            Err(e) => {
                tracing::error!("power action failed: {e}");
                self.finish_error = Some(e);
                self.show_window(ctx);
            }
        }
    }

    fn draw_limit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.limit_modal.take() else {
            return;
        };

        let dir_label = match modal.direction {
            Direction::Down => "download",
            Direction::Up => "upload",
        };

        let mut open = true;
        let mut apply = false;
        let mut cancel = false;

        egui::Window::new(format!("Set {dir_label} limit"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Process: {}", modal.name));
                ui.label(
                    egui::RichText::new("Leave empty for unlimited.")
                        .weak()
                        .small(),
                );
                ui.horizontal(|ui| {
                    // As tall as the unit box beside it, which is a button:
                    // the interact height, or its text plus padding if taller.
                    let spacing = ui.spacing();
                    let button_height = spacing.interact_size.y.max(
                        ui.text_style_height(&egui::TextStyle::Button)
                            + 2.0 * spacing.button_padding.y,
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut modal.value)
                            .desired_width(80.0)
                            .min_size(egui::vec2(0.0, button_height))
                            .vertical_align(egui::Align::Center)
                            .hint_text("e.g. 2"),
                    );
                    if resp.changed() {
                        modal.value = numeric_input(&modal.value);
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        apply = true;
                    }
                    egui::ComboBox::from_id_salt("rate-unit")
                        .selected_text(modal.unit.label())
                        .show_ui(ui, |ui| {
                            steady_rows(ui);
                            for u in RateUnit::ALL {
                                ui.selectable_value(&mut modal.unit, u, u.label());
                            }
                        });
                });
                if let Some(err) = &modal.error {
                    ui.colored_label(self.accents.block, err);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel || !open {
            return; // modal dropped
        }

        if apply {
            let trimmed = modal.value.trim().replace(',', ".");
            let limit: Option<u64> = if trimmed.is_empty() {
                None
            } else {
                match trimmed.parse::<f64>() {
                    Ok(v) if v.is_finite() && v >= 0.0 => {
                        Some((v * modal.unit.multiplier()) as u64)
                    }
                    _ => {
                        modal.error = Some("Enter a plain number, e.g. 2 or 0.5".to_string());
                        self.limit_modal = Some(modal);
                        return;
                    }
                }
            };
            let mut rule = self.base_rule(&modal.exe_path);
            rule.exe_path = modal.exe_path.clone();
            match modal.direction {
                Direction::Down => rule.down_limit = limit,
                Direction::Up => rule.up_limit = limit,
            }
            // A new limit is meant to apply, so a disabled rule comes back on.
            rule.disabled = false;
            self.send_rule(rule);
            return; // done, modal closes
        }

        // Still open, no decision yet: keep it around.
        self.limit_modal = Some(modal);
    }
}

impl eframe::App for ThrottleApp {
    /// Runs every frame, and also while the window is hidden to the tray, so
    /// everything that must keep ticking in the background lives here.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Drain pending snapshots even while hidden: the channel is unbounded.
        let incoming: Vec<Snapshot> = self.snapshot_rx.try_iter().collect();
        let mut fresh = false;
        let now = Instant::now();
        let mut countdown_started = false;
        for snap in incoming {
            // A process missing from the snapshot has exited: that is quiet.
            if let Some(watch) = &mut self.finish_watch {
                let rate = snap
                    .processes
                    .get(&watch.exe_path)
                    .map_or(0, |p| watch.config.transfer.rate(p.down_rate, p.up_rate));
                countdown_started |=
                    watch.sample(rate, now) == finish_watch::Event::CountdownStarted;
            }
            self.last_snapshot = snap;
            fresh = true;
        }
        if fresh {
            self.refresh_tray(ctx);
        }

        // The watch runs here, not in `ui`, because the window is usually
        // hidden to the tray by the time an overnight transfer finishes.
        // Near the end it comes back so the Cancel button can be reached.
        if countdown_started {
            self.start_hidden = None;
            self.show_window(ctx);
        }
        if self
            .finish_watch
            .as_ref()
            .is_some_and(|w| w.tick(now) == finish_watch::Event::Fire)
        {
            self.fire_finish_watch(ctx);
        }

        // The window exists by the first frame; enforce the target inner size
        // so stale eframe-persisted window geometry cannot shrink or stretch it,
        // and apply AlwaysOnTop if enabled.
        if self.first_frame {
            self.first_frame = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                WINDOW_WIDTH,
                WINDOW_HEIGHT,
            )));
            if self.settings.view.always_on_top {
                self.send_window_level(ctx);
            }
        }

        // At logon the startup task can run before Explorer has created the
        // taskbar. The tray icon is then only added once it appears, so wait for
        // it rather than hide with no icon to click; give up and stay visible if
        // it takes too long.
        if let Some(deadline) = self.start_hidden {
            if tray::taskbar_ready() {
                self.start_hidden = None;
                self.hide_to_tray(ctx);
            } else if Instant::now() >= deadline {
                tracing::warn!("taskbar not found; starting visible instead of in the tray");
                self.start_hidden = None;
            }
        }

        let actions: Vec<TrayAction> = self.tray_rx.try_iter().collect();
        for action in actions {
            match action {
                TrayAction::Show => {
                    self.start_hidden = None;
                    self.show_window(ctx);
                }
                TrayAction::Exit => self.exit(ctx),
                TrayAction::ToggleRule(key) => {
                    let disabled = self.last_snapshot.rules.get(&key).map(|r| r.disabled);
                    if let Some(disabled) = disabled {
                        self.set_rule_disabled(&key, !disabled);
                    }
                }
            }
        }

        // Hide when the window becomes minimised, not while it stays so: just
        // after a restore from the tray it still reads as minimised for a frame,
        // and hiding then would take a second click to bring it back.
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if minimized && !self.was_minimized && self.settings.minimize_to_tray && !self.hidden {
            self.hide_to_tray(ctx);
        }
        self.was_minimized = minimized;

        // A close must not silently disable configured limits. Keep the packet
        // engine alive in the tray while at least one active rate rule exists.
        if ctx.input(|i| i.viewport().close_requested()) {
            let has_active_limit = self.last_snapshot.rules.values().any(|rule| {
                !rule.disabled
                    && (rule.blocked || rule.down_limit.is_some() || rule.up_limit.is_some())
            });
            if (self.settings.close_to_tray || has_active_limit) && !self.exiting {
                if self.tray.is_some() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    self.hide_to_tray(ctx);
                } else if has_active_limit {
                    // Keep enforcement alive if Explorer/tray creation failed.
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                } else {
                    self.send_shutdown();
                }
            } else {
                self.send_shutdown();
            }
        }

        // Keep ticking (and draining snapshots) while hidden to the tray.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Only the window geometry is persisted by eframe; the rest of the
    /// layout is in settings.json, so a stale egui state cannot shadow it.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Ctrl plus / minus zoomed the UI: keep the new factor as the scale.
        // A scale change from the Customise window lands here already equal.
        let zoom = ctx.zoom_factor();
        if (zoom - self.settings.appearance.scale).abs() > 0.001 {
            self.settings.appearance.scale = zoom;
            self.save_settings();
        }

        if let Ok(enabled) = self.autostart_rx.try_recv() {
            self.autostart = Some(enabled);
        }

        let snap = self.last_snapshot.clone();

        // Clear a stale selection so the side panel doesn't linger.
        if let Some(sel) = &self.selected
            && !snap.processes.contains_key(sel)
        {
            self.selected = None;
        }

        if let Ok(update) = self.update_rx.try_recv() {
            self.update = Some(update);
        }

        if self.settings.view.show_filter
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            self.active_tab = NavTab::Processes;
            self.focus_filter = true;
        }

        self.draw_task_header(ui, &snap);
        self.draw_menu_bar(ui);
        self.draw_update_banner(ui);
        self.draw_finish_banner(ui);
        match self.active_tab {
            NavTab::Processes => {
                self.draw_detail_panel(ui, &snap);
                self.draw_table(ui, &snap);
                self.remember_panels(&ctx);
            }
            NavTab::Themes => self.draw_themes_page(ui),
            NavTab::View => self.draw_view_page(ui),
            NavTab::About => self.draw_about_page(ui),
            NavTab::More => self.draw_more_page(ui),
            NavTab::Settings => self.draw_settings_page(ui),
        }
        self.draw_limit_modal(&ctx);
        self.draw_finish_modal(&ctx);
        self.draw_import_error(&ctx);

        let content_rect = ctx.content_rect();
        let faint = ui.visuals().weak_text_color().gamma_multiply(0.45);
        let font_id = egui::TextStyle::Small.resolve(ui.style());
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("version_watermark"),
        ))
        .text(
            egui::pos2(content_rect.right() - 10.0, content_rect.bottom() - 6.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("Version {APP_VERSION}"),
            font_id,
            faint,
        );
    }
}

impl Drop for ThrottleApp {
    fn drop(&mut self) {
        self.send_shutdown();
    }
}

// ---------------------------------------------------------------------------
// Layout & sorting helpers
// ---------------------------------------------------------------------------

/// Render a full-width action row for the More page with wrapped text on the
/// left and a fixed-width button on the right so labels never collapse vertically.
fn more_action_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    button_label: &str,
    button_color: Option<egui::Color32>,
) -> bool {
    let mut clicked = false;
    let button_width = 140.0;
    ui.horizontal(|ui| {
        let text_width = (ui.available_width() - button_width - 16.0).max(160.0);
        ui.allocate_ui_with_layout(
            egui::vec2(text_width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(text_width);
                ui.label(egui::RichText::new(title).strong());
                ui.add(egui::Label::new(egui::RichText::new(subtitle).weak()).wrap());
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let text = match button_color {
                Some(c) => egui::RichText::new(button_label).color(c),
                None => egui::RichText::new(button_label),
            };
            clicked = ui
                .add_sized([button_width, 30.0], egui::Button::new(text))
                .clicked();
        });
    });
    ui.add_space(6.0);
    clicked
}

/// Keep rows matching `order` pinned in their previous positions while placing
/// any newly appeared rows at the end in their existing sorted order.
fn apply_frozen_order(rows: &mut Vec<(String, ProcessStats)>, order: &[String]) {
    let pos: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();
    let mut known: Vec<(usize, (String, ProcessStats))> = Vec::with_capacity(rows.len());
    let mut newcomers: Vec<(String, ProcessStats)> = Vec::new();
    for entry in rows.drain(..) {
        if let Some(&idx) = pos.get(entry.0.as_str()) {
            known.push((idx, entry));
        } else {
            newcomers.push(entry);
        }
    }
    known.sort_by_key(|(idx, _)| *idx);
    rows.extend(known.into_iter().map(|(_, entry)| entry));
    rows.extend(newcomers);
}

// ---------------------------------------------------------------------------
// Startup helpers
// ---------------------------------------------------------------------------

/// Check the startup task off the UI thread (`schtasks` takes a moment). The
/// task is re-pointed at this exe only if the exe it starts no longer exists
/// (Throttle was moved): running another copy once must not take it over.
fn spawn_autostart_check() -> Receiver<bool> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let enabled = autostart::is_enabled();
        if enabled
            && autostart::task_command().is_some_and(|cmd| !cmd.exists())
            && let Ok(exe) = std::env::current_exe()
            && let Err(e) = autostart::enable(&exe)
        {
            tracing::warn!("failed to refresh the startup task: {e:#}");
        }
        let _ = tx.send(enabled);
    });
    rx
}

// ---------------------------------------------------------------------------
// Theme and plot helpers
// ---------------------------------------------------------------------------

/// Paint a palette preview before its menu label: the background with a
/// border and one dot per accent (down, up, block).
fn draw_swatch(ui: &mut egui::Ui, palette: &theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 10.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, palette.bg);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, palette.border),
        egui::StrokeKind::Inside,
    );
    let accents = [
        palette.accents.down,
        palette.accents.up,
        palette.accents.block,
    ];
    for (i, colour) in accents.into_iter().enumerate() {
        let centre = egui::pos2(rect.left() + 3.5 * (i + 1) as f32, rect.center().y);
        painter.circle_filled(centre, 1.5, colour);
    }
}

/// A small rounded tag in the theme's warning colour, for marking a
/// feature as experimental.
fn pill(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let colour = ui.visuals().warn_fg_color;
    egui::Frame::new()
        .fill(colour.gamma_multiply(0.15))
        .stroke(egui::Stroke::new(1.0, colour))
        .corner_radius(255)
        .inner_margin(egui::Margin::symmetric(8, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(egui::RichText::new(text).small().color(colour)).selectable(false),
            );
        })
        .response
}

/// Dropdown rows are unframed until hovered, and a hovered frame is larger
/// by its stroke. Dropping the stroke, as menus do, keeps the rows still.
fn steady_rows(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.bg_stroke = egui::Stroke::NONE;
    }
}

/// The id to store an imported palette under: its own, unless it is empty
/// or would be shadowed by a bundled theme, which `theme::find` prefers.
fn custom_theme_id(id: &str) -> String {
    let id = id.trim();
    if id.is_empty() {
        return "imported".to_string();
    }
    let taken =
        theme::BUILTIN.iter().any(|(b, _)| *b == id) || theme::builtin().any(|p| p.id == id);
    if taken {
        format!("{id}-imported")
    } else {
        id.to_string()
    }
}

/// A seed for "Surprise me" from the clock; no need for a random crate.
fn time_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() ^ u64::from(d.subsec_nanos()))
        .unwrap_or(0)
}

/// Map `seed` to an index below `len` (which must be non zero). The seed is
/// mixed first: Windows clocks tick in 100 ns steps, so the raw nanoseconds
/// share factors with many list lengths.
fn random_index(len: usize, seed: u64) -> usize {
    let mut x = seed;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    (x % len as u64) as usize
}

// ---------------------------------------------------------------------------
// Shell helpers
// ---------------------------------------------------------------------------

/// Open a URL in the default browser.
fn open_url(ctx: &egui::Context, url: &str) {
    ctx.open_url(egui::OpenUrl::new_tab(url));
}

/// Open a file with its default application, or a folder in Explorer.
/// Best-effort: failures are logged, never surfaced as errors.
/// A square folder icon button of `side` points. It uses the theme's text
/// colours, which are chosen to read against the panel in every palette:
/// the weak text colour at rest, the full text colour under the pointer,
/// over a faint translucent background.
fn folder_button(ui: &mut egui::Ui, side: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    let visuals = ui.visuals();
    let colour = if response.hovered() {
        visuals.text_color()
    } else {
        visuals.weak_text_color()
    };
    // The front flap is a step towards the panel colour, for a little depth.
    let flap_colour = colour.lerp_to_gamma(visuals.panel_fill, 0.3);
    let painter = ui.painter();
    if response.hovered() {
        let bg = visuals.text_color().gamma_multiply(0.1);
        painter.rect_filled(rect, egui::CornerRadius::same(4), bg);
    }
    // A tab on the top left, the body under it and the front flap.
    let r = rect.shrink(side * 0.22);
    let tab = egui::Rect::from_min_size(r.min, egui::vec2(r.width() * 0.42, r.height() * 0.3));
    let body = egui::Rect::from_min_max(egui::pos2(r.min.x, r.min.y + r.height() * 0.16), r.max);
    let flap = egui::Rect::from_min_max(egui::pos2(r.min.x, r.min.y + r.height() * 0.45), r.max);
    painter.rect_filled(tab, egui::CornerRadius::same(2), colour);
    painter.rect_filled(body, egui::CornerRadius::same(2), colour);
    painter.rect_filled(flap, egui::CornerRadius::same(2), flap_colour);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn open_path(path: &std::path::Path) {
    if let Err(e) = std::process::Command::new("explorer").arg(path).spawn() {
        tracing::warn!("failed to open {}: {e}", path.display());
    }
}

// ---------------------------------------------------------------------------
// Fallback error window (shown when the backend can't start, e.g. not elevated
// or WinDivert is missing).
// ---------------------------------------------------------------------------

pub struct ErrorApp {
    message: String,
}

impl ErrorApp {
    pub fn new(message: String) -> Self {
        Self { message }
    }
}

impl eframe::App for ErrorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.heading("Throttle could not start");
            });
            ui.add_space(12.0);
            ui.label(
                "Throttle could not open WinDivert, the network driver it uses to \
                 measure and limit traffic. The details below say why.",
            );
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Details:").strong());
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(
                    egui::RichText::new(&self.message)
                        .monospace()
                        .color(theme::Accents::DEFAULT.block),
                );
            });
            ui.add_space(12.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Copy details").clicked() {
                    ui.ctx().copy_text(self.message.clone());
                }
                if ui.button("Close").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plot_line_width_is_available() {
        let width = View::default().plot_line_width;
        assert!(LINE_WIDTH_CHOICES.iter().any(|(w, _)| *w == width));
    }

    #[test]
    fn default_view_shows_every_column() {
        assert_eq!(visible_columns(&View::default()), TableColumn::ALL.to_vec());
    }

    #[test]
    fn hidden_columns_keep_the_name() {
        let view = View {
            show_flows: false,
            show_down: false,
            show_up: false,
            show_down_total: false,
            show_up_total: false,
            show_rule: false,
            ..View::default()
        };
        assert_eq!(visible_columns(&view), vec![TableColumn::Name]);
        let view = View {
            show_up: false,
            ..View::default()
        };
        let columns = visible_columns(&view);
        assert!(!columns.contains(&TableColumn::Up));
        assert_eq!(columns.len(), 6);
    }

    #[test]
    fn limit_field_keeps_only_a_number() {
        assert_eq!(numeric_input("dsadsa"), "");
        assert_eq!(numeric_input("2"), "2");
        assert_eq!(numeric_input("0.5"), "0.5");
        assert_eq!(numeric_input("1,5"), "1,5");
        assert_eq!(numeric_input("1.2.3"), "1.23");
        assert_eq!(numeric_input("12 MB/s"), "12");
        assert_eq!(numeric_input("-3e5"), "35");
    }

    #[test]
    fn rule_summary_marks_disabled_rules() {
        let rule = Rule {
            exe_path: "c:\\x\\a.exe".to_string(),
            down_limit: Some(2 * 1024 * 1024),
            up_limit: None,
            blocked: false,
            disabled: true,
        };
        assert_eq!(rule_summary(Some(&rule)), "Off: Dn 2.00 MB/s");
        let active = Rule {
            disabled: false,
            ..rule.clone()
        };
        assert_eq!(rule_summary(Some(&active)), "Dn 2.00 MB/s");
        let blocked = Rule {
            blocked: true,
            ..rule
        };
        assert_eq!(rule_summary(Some(&blocked)), "Off: BLOCKED");
        assert_eq!(rule_summary(None), "-");
    }

    #[test]
    fn active_means_moving_data_in_either_direction() {
        let idle = ProcessStats::default();
        assert!(!is_active(&idle));
        assert!(is_active(&ProcessStats {
            up_rate: 1,
            ..ProcessStats::default()
        }));
        assert!(is_active(&ProcessStats {
            down_rate: 1,
            ..ProcessStats::default()
        }));
    }

    #[test]
    fn filter_matches_name_or_path_ignoring_case() {
        let stats = ProcessStats {
            name: "Chrome.exe".to_string(),
            exe_path: "c:\\program files\\google\\chrome.exe".to_string(),
            ..ProcessStats::default()
        };
        assert!(matches_filter(&stats, ""));
        assert!(matches_filter(&stats, "  "));
        assert!(matches_filter(&stats, "CHROME"));
        assert!(matches_filter(&stats, "google"));
        assert!(!matches_filter(&stats, "firefox"));
    }

    #[test]
    fn column_ids_are_unique() {
        let mut ids: Vec<&str> = TableColumn::ALL.iter().map(|c| c.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TableColumn::ALL.len());
    }

    #[test]
    fn random_index_stays_in_range_and_varies() {
        let mut seen = std::collections::HashSet::new();
        // Seeds 100 ns apart, as a Windows clock gives them.
        for i in 0..200u64 {
            let idx = random_index(20, 1_700_000_000 ^ (i * 100));
            assert!(idx < 20);
            seen.insert(idx);
        }
        assert!(seen.len() > 10, "only {} distinct picks", seen.len());
        assert_eq!(random_index(1, 12345), 0);
    }

    #[test]
    fn custom_ids_never_shadow_bundled_themes() {
        assert_eq!(custom_theme_id("my-theme"), "my-theme");
        assert_eq!(custom_theme_id("  "), "imported");
        assert_eq!(custom_theme_id(theme::DEFAULT_ID), "system-imported");
        if let Some(p) = theme::builtin().next() {
            let id = custom_theme_id(&p.id);
            assert_ne!(id, p.id);
            assert!(theme::find(&id, &[]).is_none());
        }
    }

    #[test]
    fn frozen_order_keeps_existing_rows_pinned_and_appends_newcomers() {
        let make = |name: &str, down: u64| {
            (
                name.to_string(),
                ProcessStats {
                    name: name.to_string(),
                    exe_path: name.to_string(),
                    down_rate: down,
                    ..ProcessStats::default()
                },
            )
        };
        // Previous display order had steam above brave.
        let previous = vec!["steam.exe".to_string(), "brave.exe".to_string()];
        // Next frame brave surged ahead of steam, plus discord appeared.
        let mut rows = vec![
            make("brave.exe", 5_000_000),
            make("steam.exe", 3_000_000),
            make("discord.exe", 100_000),
        ];
        apply_frozen_order(&mut rows, &previous);
        let keys: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["steam.exe", "brave.exe", "discord.exe"]);
        // Live rates remain updated in-place.
        assert_eq!(rows[0].1.down_rate, 3_000_000);
        assert_eq!(rows[1].1.down_rate, 5_000_000);
    }
}
