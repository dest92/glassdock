<div align="center">

# GlassDock

**A lightweight, macOS-inspired liquid glass dock for Windows 11 — built natively in Rust.**

[![Platform](https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4?style=flat-square&logo=windows11&logoColor=white)](https://github.com/dest92/glassdock)
[![Rust](https://img.shields.io/badge/rust-1.98.1-DEA584?style=flat-square&logo=rust&logoColor=black)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-2EA44F?style=flat-square)](LICENSE)
[![Release](https://img.shields.io/github/actions/workflow/status/dest92/glassdock/release.yml?style=flat-square&label=release)](https://github.com/dest92/glassdock/actions/workflows/release.yml)

[Features](#-features) •
[Installation](#-installation) •
[Shortcuts](#-keyboard-shortcuts) •
[Performance & Privacy](#-performance--privacy) •
[Build from Source](#-building-from-source) •
[License](#-license)

</div>

---

## Overview

**GlassDock** is a fast, customizable desktop dock for Windows 11 written in Rust directly against native Windows Composition, Direct2D, and Direct3D APIs. It brings pinned and running apps, live window previews, file stacks, built-in docklets, and a searchable Launchpad together inside a translucent liquid glass aesthetic.

---

## ✨ Features

### Liquid Glass Visuals
- **Native Windows Composition Backdrop**: Customizable blur, saturation, tint opacity, and adaptive wallpaper tinting.
- **Liquid Glass Icon Effects**: Configurable glass body, bevel lighting, specular shine, gloss, shadows, and dynamic cursor-tracking light — or switch to native Windows icons and custom icon packs.
- **Themes & Reflections**: Supports `System`, `Light`, and `Dark` modes, optional dock reflections, and running-app indicators (`dot`, `bar`, `glow`, or `none`).

### Layout & Behavior
- **Flexible Placement**: Dock along any screen edge (`bottom`, `top`, `left`, `right`), set alignment (`start`, `center`, `end`), and adjust edge offset.
- **Multi-Monitor & Auto-Hide**: Keep the dock on your primary display or follow the cursor across monitors, with `off`, `always`, or `smart` auto-hide and optional Windows taskbar hiding.
- **Smooth Interactions**: Hover magnification, launch bounce animations, drag-and-drop support, scroll-to-cycle windows, and configurable middle-click actions (`new_window`, `close`, `minimize`).

### Productivity & Docklets
- **Live Window Previews**: Inspect open windows directly from the dock on hover.
- **Glass Start Menu & Launchpad**: Browse pinned apps or search all installed applications.
- **File Stacks & Built-in Docklets**: Add file stacks and utility docklets (`clock`, `volume`, `battery`, `desktop`, `trash`, `media`, `launchpad`).

---

## ⌨️ Keyboard Shortcuts

When global hotkeys are enabled in settings:

| Shortcut | Action |
| :--- | :--- |
| `Ctrl` + `Alt` + `1`–`9` | Launch or focus dock item 1–9 |
| `Ctrl` + `Alt` + `D` | Focus and navigate the dock via keyboard |
| `Ctrl` + `Alt` + `A` | Open Launchpad (All Apps) |
| `Ctrl` + `Alt` + `S` | Open GlassDock Settings |

---

## 🚀 Installation

### From GitHub Releases

1. Download and extract **`GlassDock-Windows-x64.zip`** from the [Releases](https://github.com/dest92/glassdock/releases) page (contains the Authenticode-signed executable).
2. Run the installer from PowerShell:
   ```powershell
   .\install.ps1
   ```
   GlassDock installs per-user under `%LOCALAPPDATA%\Programs\GlassDock`, creates a Start Menu shortcut, and stores its configuration in `%APPDATA%\GlassDock\config.toml`.

### Updating
Close GlassDock from its context menu, extract the new release archive, and run `.\install.ps1` again.

### Uninstalling
Close GlassDock and run:
```powershell
.\uninstall.ps1
```
Your settings in `%APPDATA%\GlassDock` are preserved by default. To remove all local settings and data as well, pass `-PurgeSettings`:
```powershell
.\uninstall.ps1 -PurgeSettings
```

---

## ⚡ Performance & Privacy

- **Performance Profiles**: Choose between **Quality**, **Balanced**, and **Efficient** during first-run onboarding or anytime in **Settings → Performance**. Tweaking individual performance-sensitive options switches the profile to **Custom** while keeping visual appearance presets independent.
- **Battery & Memory Friendly**: Automatically scales back effects when Windows Battery Saver is active, and enables Windows Segment Heap via the application manifest to release memory promptly after transient spikes.

> [!NOTE]
> **Zero Telemetry**: GlassDock does not send analytics or telemetry of any kind. Optional diagnostic reports are written locally to `%APPDATA%\GlassDock\diagnostics.txt` and contain only aggregate counters and process memory metrics — never app paths or window titles.

---

## 🛠️ Building from Source

### Prerequisites
- **Windows 11** (`x86_64`)
- **Rust `1.98.1`** (Edition 2024) with the **MSVC toolchain** (`x86_64-pc-windows-msvc`)

### Build & Test
```powershell
cargo test --locked
cargo build --release --locked
```
The release binary is written to `target\release\glassdock.exe`.

### End-to-End & Runtime Profiling
- `e2e\settings_e2e.ps1` exercises the Settings window and performance profiles.
- `e2e\measure-runtime.ps1` samples working set, private memory, and CPU usage for a chosen state while verifying the target process PID does not change during capture:
  ```powershell
  .\e2e\measure-runtime.ps1 -ProcessId 1234 -State idle -CsvPath .\idle.csv
  ```
  Repeat with `hover`, `preview`, and `reload` on the same machine, resolution, and duration to compare profiles.

---

## 🔐 Signed Releases (CI/CD)

Pushing a `v*` tag (or triggering the workflow manually via `workflow_dispatch`) runs [.github/workflows/release.yml](.github/workflows/release.yml):
1. Runs `cargo test --locked`.
2. Builds the `x86_64-pc-windows-msvc` release binary.
3. Signs `glassdock.exe` with Authenticode using Windows SDK `signtool.exe`.
4. Packages `GlassDock-Windows-x64.zip` and publishes a GitHub Release.

Before tagging a release, configure these repository secrets:
- `GLASSDOCK_SIGNING_PFX` — Base64-encoded `.pfx` code-signing certificate.
- `GLASSDOCK_SIGNING_PASSWORD` — Certificate password.

The workflow fails fast if either secret is missing or signing fails.

---

## 📄 License

GlassDock is licensed under the [MIT License](LICENSE).
