# NightRun

**A totally vibe coded, blazingly fast™ port and dev-service manager written in Rust.** 🌙🦀

A native desktop GUI for Windows, built with [egui](https://github.com/emilk/egui). No Electron, no web view, just the Windows APIs and a lot of prompting.

![NightRun in light and dark theme](docs/screenshot.png)

## Features

**Ports and processes**
- Live scan of every listening and connected TCP / UDP port, IPv4 and IPv6, through the native Windows IP Helper API
- Per process: PID, parent, exe path, full command line, working directory, CPU, RAM, start time, user and elevation
- Virtualized table with multi-column sorting, fuzzy search (port, `:port`, name, PID, command line, folder, project, protocol, state) and filter chips (`Dev only`, `Listening`, `Pinned`, `TCP` / `UDP`)
- Newly opened ports are highlighted for a moment, so you see what your last command started
- Pin favorites, export to CSV or JSON

**Actions**
- Kill a process or a whole process tree, with a confirmation for system and elevated processes
- Open in browser, open the folder in Explorer, open a terminal in its working directory
- Copy URL, PID, command line or exe path
- Save any running process as a dev service in one click

**Process inspector and explorer**
- Live CPU and RAM sparklines, uptime, threads, and every port the process owns
- Interactive parent / child process tree
- Process Explorer style dialog to browse, filter and terminate processes

**Dev services**
- Named local commands with expected port, working directory, color, group and auto-restart
- Start, stop and restart one, a group or everything at once
- Live stdout / stderr in a searchable console, and an embedded interactive terminal (ConPTY)
- Services are linked to the ports they actually listen on
- Bulk import: scan folders for `.bat`, `.cmd`, `.ps1`, `package.json` scripts, Cargo binaries and Docker Compose files, with suggested names, ports and groups

**RAM overview**
- Treemap and ranked list of the biggest memory consumers, grouped by project or by process

**Mini-HUD**
- Small always-on-top overlay with your services and their state
- Switches on automatically when NightRun is minimized or in the background
- Global hotkey (default `Ctrl+Alt+P`) brings the main window back from anywhere

**Quality of life**
- Light, dark and system theme, **compatible with VS Code themes** (browse and install themes directly from Open VSX)
- Command palette (`Ctrl+K`, `Ctrl+Shift+P` or `F1`), launcher that runs any service or script of any project — `.bat`, `.cmd`, `.ps1`, `.sh`, `package.json`, Cargo, Docker Compose — or jumps to a port (`Ctrl+P`)
- UI zoom (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`) and compact density

## Requirements

- Windows (for macOS and Linux see [below](#macos-and-linux))
- [Rust](https://rustup.rs) (edition 2024), to build it

## Build

```powershell
git clone https://github.com/JanBN/NightRun.git
```

```powershell
cd NightRun
```

```powershell
.\build.bat nobump
```

The result is `dist\NightRun.exe`, a single executable you can put anywhere.

Or use Cargo directly:

```powershell
cargo run --release -p nightrun-app
```

### macOS and Linux

> **Not supported yet.** NightRun is developed and tested on Windows only. The port scanner, process inspection, hotkey and terminal call Windows APIs directly. The UI toolkit (`eframe` / `egui`) is cross-platform, so a port would have to replace those parts.

### Versioning

The version lives in one place, `version` in the root `Cargo.toml`.

| Command | Version change |
| --- | --- |
| `build.bat` | patch: 0.1.5 → 0.1.6 |
| `build.bat minor` | minor: 0.1.5 → 0.2.0 |
| `build.bat major` | major: 0.1.5 → 1.0.0 |
| `build.bat nobump` | none |

A failed build leaves the version unchanged. To release, commit and tag the commit `vX.Y.Z`.

### Tests

```powershell
cargo test
```

## Where settings live

Settings, saved dev services, pinned ports and installed themes are stored in `%APPDATA%\NightRun`. Set `NIGHTRUN_CONFIG_DIR` to use a different folder, for example for a portable setup.

## Disclaimer

This project is vibe coded. It can kill processes and run commands on your machine, so double-check before you terminate something you do not recognize.

## License

[MIT](LICENSE)
