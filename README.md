# Throttle (FlowLimit fork)

A Windows application for monitoring per-process network traffic and setting
download or upload limits. It is written in Rust and uses WinDivert to inspect
and shape packets.

## Features

- Live per-process download/upload rates, totals, and active flow counts.
- Per-process download and upload limits, plus traffic blocking.
- Rules saved by executable path and reapplied when the process starts again.
- Search, sorting, selectable table columns, process details, and history plots.
- System tray controls, startup options, themes, and a browser-based UI preview.

## Run

Download the latest Windows installer from the
[FlowLimit releases](https://github.com/oscarrego/FlowLimit/releases).
The release installer bundles `WinDivert.dll` and `WinDivert64.sys`. Throttle
requires Administrator access to start the WinDivert driver; Windows will show
a UAC prompt. If the driver is blocked by endpoint protection, allow the
signed WinDivert files or consult your administrator.

Some VPN or web-filtering products redirect browser traffic through a local
proxy. In that case, set the rule on the proxy process shown in Throttle.

## Develop and build

- Run `start.bat` to open the Vite UI preview in your browser. Node.js is
  required; the script installs the preview dependency on first run.
- Run `build.bat` to compile the release app and create a timestamped installer
  and a standalone `Throttle-Uninstall.exe` under `outputs`. A stable Rust
  toolchain and Inno Setup 6 are required.
- The installer includes the WinDivert runtime files, creates Start Menu
  shortcuts, and registers an uninstaller.

For a manual release build, use `cargo build --release`. The WinDivert import
library is vendored under `vendor/WinDivert-2.2.2-A/x64`; copy the matching
`WinDivert.dll` and `WinDivert64.sys` beside the executable before running it.

## License

FlowLimit's application code is MIT licensed. WinDivert is a separate
LGPL-licensed component; its license is included under `vendor/WinDivert-2.2.2-A`.

Original project and author credit: [Throttle by FrancescoCoding](https://github.com/FrancescoCoding/Throttle).
