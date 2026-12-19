# NightPorts

A blazingly fast, native Windows desktop **Developer Process & Port Manager** built with Rust and `egui`/`eframe` in the visual style of NightDB.

## Features

- **Real-time Windows Port & Process Scanner** — Uses native Windows IP Helper API (`GetExtendedTcpTable` / `GetExtendedUdpTable` for IPv4 & IPv6), Toolhelp32, `QueryFullProcessImageNameW`, `K32GetProcessMemoryInfo`, `NtQueryInformationProcess`, and PEB inspection for PID, PPID, exe path, full command line, CWD, CPU%, RAM MB, start time, user, and elevation/system classification.
- **Virtualized Ports Table** — Instant multi-column sorting, search bar (matches port, `:port`, process name, PID, command line, CWD, project hint, protocol, state), and quick filter chips (`Dev Only`, `Listening`, `Pinned`, `All / TCP / UDP`). Newly appeared ports are highlighted briefly and logged in session history.
- **One-Click Actions & Safety** — Kill Process / Kill Process Tree with safety confirmation dialogs for system/elevated processes, Open in Browser, Copy URL/PID/Command Line/Exe Path, Open Folder in Explorer, Open Terminal in CWD, Pin/Unpin favorites, and Save as Dev Service.
- **Process Inspector Panel** — Live CPU% & RAM MB sparklines, uptime, threads, user/elevation badges, exe/CWD/command line with copy buttons, interactive parent/child process tree, and all ports owned by the selected PID.
- **Dev Services Manager** — Define named local dev commands with expected port, working dir, group color, and auto-restart. Start/Stop/Restart individually or all at once, stream live stdout/stderr logs in a searchable console viewer, and automatically link running services to their live listening ports.
- **Theme System & Open VSX Store** — Full Light / Dark / System mode, VS Code JSONC theme import, built-in `Ctrl+K Ctrl+T` live-preview Theme Picker, and live Open VSX Marketplace search & install.
- **Command Palette & Quick Jump** — `Ctrl+K` / `Ctrl+Shift+P` / `F1` Command Palette, `Ctrl+P` Quick Jump to ports/processes/services, UI Zoom (`Ctrl+=`/`Ctrl+-`/`Ctrl+0`), Compact Density, and CSV/JSON export.

## Build & Run

```bat
.\build.bat          :: bumps patch version and outputs dist\NightPorts.exe
.\build_no_bump.bat  :: builds without bumping version
```

Run tests:

```powershell
cargo test
```

## Configuration

Settings, saved dev services, pinned ports, and installed VS Code themes live under `%APPDATA%\NightPorts`. Set `NIGHTPORTS_CONFIG_DIR` to override the directory (e.g., for portable usage or tests).
