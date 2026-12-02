//! Cached process labels and small shell icons for the process table.

use std::mem::size_of;
use std::ptr;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx};
use windows::core::PCWSTR;

pub struct ProcessVisual {
    pub name: String,
    /// RGBA pixels in row-major order, 16 by 16.
    pub pixels: Vec<eframe::egui::Color32>,
}

const ICON_EDGE: i32 = 16;

/// Read a friendly executable description and its small Windows shell icon.
/// The caller caches the result, so shell and version-resource work happens
/// once per executable rather than on every UI frame.
pub fn load(path: &str) -> Option<ProcessVisual> {
    if path.eq_ignore_ascii_case("<unknown>") || path.eq_ignore_ascii_case("system") {
        return None;
    }

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut info = SHFILEINFOW::default();
        let flags = SHGFI_ICON | SHGFI_SMALLICON | SHGFI_DISPLAYNAME;
        let found = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        if found == 0 || info.hIcon.0.is_null() {
            return None;
        }

        let name = if path
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("throttle.exe"))
        {
            "Throttle".to_string()
        } else {
            file_description(&wide)
                .or_else(|| {
                    let end = info
                        .szDisplayName
                        .iter()
                        .position(|&ch| ch == 0)
                        .unwrap_or(info.szDisplayName.len());
                    let display = String::from_utf16_lossy(&info.szDisplayName[..end]);
                    (!display.is_empty()).then_some(display)
                })
                .unwrap_or_else(|| path.rsplit(['\\', '/']).next().unwrap_or(path).to_string())
        };

        let pixels = draw_icon(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        pixels.map(|pixels| ProcessVisual { name, pixels })
    }
}

unsafe fn file_description(path: &[u16]) -> Option<String> {
    let path = PCWSTR(path.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(path, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(path, None, size, data.as_mut_ptr().cast()) }.ok()?;

    let mut translation_ptr = ptr::null_mut();
    let mut translation_len = 0u32;
    let translation_query: Vec<u16> = "\\VarFileInfo\\Translation"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let translated = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(translation_query.as_ptr()),
            &mut translation_ptr,
            &mut translation_len,
        )
    }
    .as_bool();

    let translations: Vec<(u16, u16)> = if translated && translation_len >= 4 {
        let count = translation_len as usize / (2 * size_of::<u16>());
        unsafe { std::slice::from_raw_parts(translation_ptr.cast::<u16>(), count * 2) }
            .chunks_exact(2)
            .map(|pair| (pair[0], pair[1]))
            .collect()
    } else {
        vec![(0x0409, 0x04b0)]
    };

    for (language, codepage) in translations {
        let query: Vec<u16> =
            format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
        let mut value_ptr = ptr::null_mut();
        let mut value_len = 0u32;
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(query.as_ptr()),
                &mut value_ptr,
                &mut value_len,
            )
        }
        .as_bool();
        if ok && !value_ptr.is_null() && value_len > 0 {
            let value =
                unsafe { std::slice::from_raw_parts(value_ptr.cast::<u16>(), value_len as usize) };
            let end = value.iter().position(|&ch| ch == 0).unwrap_or(value.len());
            let name = String::from_utf16_lossy(&value[..end]).trim().to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

unsafe fn draw_icon(
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<Vec<eframe::egui::Color32>> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            return None;
        }

        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ICON_EDGE,
            biHeight: -ICON_EDGE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits = ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) if !bits.is_null() => bitmap,
            _ => {
                let _ = DeleteDC(dc);
                return None;
            }
        };
        ptr::write_bytes(bits.cast::<u8>(), 0, (ICON_EDGE * ICON_EDGE * 4) as usize);
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let drawn = DrawIconEx(dc, 0, 0, icon, ICON_EDGE, ICON_EDGE, 0, None, DI_NORMAL).is_ok();
        let bytes = if drawn {
            let raw =
                std::slice::from_raw_parts(bits.cast::<u8>(), (ICON_EDGE * ICON_EDGE * 4) as usize);
            let has_alpha = raw.chunks_exact(4).any(|px| px[3] != 0);
            raw.chunks_exact(4)
                .map(|px| {
                    let alpha = if has_alpha {
                        px[3]
                    } else if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                        255
                    } else {
                        0
                    };
                    eframe::egui::Color32::from_rgba_premultiplied(px[2], px[1], px[0], alpha)
                })
                .collect()
        } else {
            Vec::new()
        };
        let _ = SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        (!bytes.is_empty()).then_some(bytes)
    }
}
