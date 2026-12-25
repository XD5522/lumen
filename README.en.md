# Lumen — Case Lighting Manager (Native Desktop)

[简体中文](README.md) | English

Lumen is a small **Rust** desktop utility for controlling PC case and motherboard lighting through the **OpenRGB SDK**. Its main purpose is reliable **scheduled lighting on/off**, something motherboard vendor software often lacks, plus manual power, color, and brightness control. By default, Lumen only takes over chassis/motherboard-class lighting; other devices such as GPUs, RAM, keyboards, and controllers remain visible and can be enabled individually, with an independent static color, brightness, or a keep-off scheme.

One `lumen.exe` contains the **native desktop window, system tray, scheduler and state machine, local API, OpenRGB supervisor, and autostart setup**. Run it directly and a native WinUI 3 / Fluent-style window opens. Closing the window sends it to the system tray; no browser, command line, or `.bat`/`.ps1` scripts are required for normal use.

> Current version: `0.1.0`, MIT License (see [LICENSE](LICENSE)). See [docs/DESIGN.md](docs/DESIGN.md) for implementation details and [config.example.toml](config.example.toml) for a commented configuration example.

![Native overview — real OpenRGB backend, mainboard only by default](docs/screenshot-native.png)

*Native overview (real OpenRGB backend): OpenRGB SDK connected; by default only the test mainboard is controlled. In this screenshot two devices were enumerated and only one device / one LED is controlled; other devices are not written. Left navigation: Overview / Schedule / Devices / Logs.*

## Features

- **Native window + system tray**: An `eframe/egui 0.31` WinUI 3 / Fluent-style UI drawn natively, with `tray-icon` for the tray icon/menu and `rfd` for system file dialogs. No browser, no embedded WebView, and no command line needed for daily use.
- **Chassis/mainboard lighting by default, other devices opt-in**: The default categories are `Mainboard / Case / Case Fan / Strip / Power Supply / Cooler` (localized Chinese kind names in the config). GPUs, RAM, keyboards, mice, and controllers are listed but not written unless enabled in the Devices page or in `[[backend.device_settings]]`.
- **A lighting scheme per device**: Each controlled device can `inherit` the global color/brightness, use its own `custom` color and 1–100 brightness, or stay `off` while the global light is on. Turning the global light off (or a manual off) makes every controlled device black. A per-device scheme never changes the global settings or other devices.
- **Reliable scheduling**: Recurring on/off rules by local weekday and time; missed points after sleep/shutdown are caught up; an off/on conflict in the same minute resolves to off.
- **Manual override ends only at a real scheduled time**: A manual switch that differs from the automatic target enters manual override. Adding, editing, enabling, disabling, or deleting rules does not clear it. It ends when the next scheduled point actually arrives, or when you run `lumen auto` / choose Restore Auto in the GUI or tray.
- **One executable, resident in the background**: Native UI, tray, scheduler, OpenRGB supervision, and the local API all live in one `lumen.exe` (the local API runs on a background thread). No extra runtime or scripts.
- **Single-file download**: The GitHub **Releases** page provides `Lumen-v0.1.0-windows-x64.exe` for Windows x64; save and double-click to run. A source build produces the same single `lumen.exe` with identical functionality.
- **Two Windows autostart paths**: First try a **highest-privilege logon scheduled task** named `Lumen Lighting Daemon`. If that fails, fall back to the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Lumen` (written via the Win32 Registry API directly). On Linux, a systemd user service is used.
- **OpenRGB supervision**: Run `lumen install --openrgb-path <full path to OpenRGB.exe>` from an administrator terminal, or select `OpenRGB.exe` in the GUI. Lumen then starts `OpenRGB.exe --server` in the background and keeps it supervised; you do not launch OpenRGB manually.
- **Mock demo mode**: Running `lumen.exe` directly without a config creates a Mock demo config and opens the window without touching real hardware. The demo backend has a mainboard (24 LEDs) and a case fan (48 LEDs) controlled by default (72 LEDs total), plus a RAM stick (10 LEDs) that is visible but off by default and can be enabled in the Devices page.
- **Advanced command line**: `lumen status`, `lumen on/off`, `lumen schedule ...` and friends talk to the running instance over the local API. Daily use does not require them.

## How It Works and Requirements

```text
┌──────────────────── lumen.exe (GUI process, single instance) ─────────────────────┐
│ Main thread: eframe/egui native window + tray-icon tray + rfd file dialog         │
│            │ short-lived lock: read-only status snapshot / small Core operations   │
│            ▼                                                                     │
│      Arc<Mutex<Core>>  ◄──────────────►  lumen-api background thread (tokio)     │
│                                            ├─ local HTTP API (127.0.0.1 only)    │
│                                            └─ 300 ms scheduler + state machine   │
│                                                     │                           │
│                       ┌─────────────────────────────┴────────────────┐          │
│                       ▼                                              ▼          │
│            OpenRGB SDK TCP 127.0.0.1:6742                    Mock demo devices  │
│                       │                                                         │
│               OpenRGB.exe --server (started/supervised by Lumen)                │
│                       ▼                                                         │
│                motherboard / case RGB devices                                   │
└─────────────────────────────────────────────────────────────────────────────────┘
        ▲ local HTTP API (loopback only)                    ▲
   CLI (lumen status/on/schedule...)                 tray menu / /api/gui/show
  Config directory (default %APPDATA%\Lumen): config.toml, state.json, daemon.log
```

1. **OpenRGB must be installed separately.** Lumen does not bundle OpenRGB, drivers, or device databases. It connects to `127.0.0.1:6742` by default. First confirm OpenRGB itself can see your motherboard/case lighting controller (for example the ARGB controller and case lighting on a motherboard); support depends on your OpenRGB version, hardware, and firmware. The current real deployment uses OpenRGB 1.1 portable at `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`.
2. **Two ways to connect real hardware:**
   - From an **administrator terminal**, run `lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"`: this writes the real backend config, installs a highest-privilege logon autostart, and starts Lumen in the system tray. This is the recommended path.
   - Run `lumen.exe` directly and select `OpenRGB.exe` in the native window: the GUI switches the backend to OpenRGB, stores the executable path, and supervises OpenRGB. It does **not** install autostart; run `install` if you want Lumen to start at logon.
3. **No manual OpenRGB launch after supervision is enabled.** Lumen starts `OpenRGB.exe --server` when it cannot connect and keeps it supervised. You can also set `backend.manage_server = false` and run an SDK server yourself; remote OpenRGB servers are never supervised by Lumen.
4. Building from source requires a stable Rust toolchain supporting the 2024 edition (`cargo` / `rustc`). Running a compiled `lumen.exe` does not require Rust. Windows is the primary platform; on Linux, a systemd user service starts Lumen with the graphical session.

### Important Boundaries

- **Turning lights off is a software blackout.** Lumen writes RGB `[0, 0, 0]` to every LED of each controlled device. It does **not** cut the motherboard 5V ARGB rail, PSU power, or any physical power. Devices may remain powered in standby.
- **Lumen cannot guarantee control when:** OpenRGB does not detect a device; the device has no `Direct` or per-LED-color mode; or the BIOS, vendor lighting software, another RGB tool, or firmware takes the controller back. Lumen may report an error, leave the lights unchanged, or be overridden by the other program.
- **Each device is a single static color; no per-LED, zone, or dynamic effects.** All LEDs on one controlled device share one color (global, its own custom color/brightness, or black for keep-off). Applying a frame switches controlled devices to `Direct` or another per-LED-capable mode. Hardware effects, music sync, multi-zone gradients, per-LED patterns, and multiple colors inside one device are not supported.
- **Verified on a real deployment (not a guarantee for every machine):** OpenRGB 1.1 portable runs under Lumen's supervision as `OpenRGB.exe --server`; OpenRGB detected a mainboard, a discrete GPU, a keyboard, and a gamepad controller (specific models are not disclosed). Under the default category policy Lumen controlled only the mainboard (1 of 4 devices). In verification, the GPU was enabled in the Devices page; the setting persisted in `[[backend.device_settings]]` across a restart, and the selected mainboard + GPU ran with `scheme=inherit`, 5 LEDs total, global `#4FC3F7` at 80%, `in_sync=true`. Keyboard and controller remained uncontrolled. `lumen off` / `lumen auto` verified the real write path. A separate isolated daemon instance applied a custom scheme `#FF8800` at 60% to the real mainboard (`in_sync=true`), after which the main instance restored global `#4FC3F7` at 80%. **Not yet verified:** keyboard/controller writes, a custom scheme on the real GPU, other boards/OpenRGB versions, a logoff/logon autostart trigger, and Linux systemd. See [Development and Testing](#development-and-testing).

## Download and Quick Start

### 1. Download from GitHub Releases (recommended for most users)

Download **`Lumen-v0.1.0-windows-x64.exe`** from [GitHub Releases v0.1.0](https://github.com/XD5522/lumen/releases/tag/v0.1.0) (direct link: [Lumen-v0.1.0-windows-x64.exe](https://github.com/XD5522/lumen/releases/download/v0.1.0/Lumen-v0.1.0-windows-x64.exe); source: [XD5522/lumen](https://github.com/XD5522/lumen)):

- **Single file, no installer, double-click to run.** On first run without a config, Lumen creates a Mock demo config and opens the native window; it does not touch real lighting.
- **For real lighting, install OpenRGB separately**, then either select `OpenRGB.exe` in the Devices page or run `install --openrgb-path` from an administrator terminal to add logon autostart.
- The `v0.1.0` Windows x64 release is **12,308,480 bytes** with SHA-256 `9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`. The repository's [dist/lumen.exe](dist/lumen.exe) has the same hash as this release build; the Release asset name includes version and platform.
- **Download vs. source build:** the Release asset is exactly the single `lumen.exe` produced by `cargo build --release`, with identical functionality. The download does not need a Rust toolchain.
- The Release asset and `SHA256SUMS.txt` are published together at [v0.1.0 Release](https://github.com/XD5522/lumen/releases/tag/v0.1.0).

### 2. Build from Source (optional)

Put `lumen.exe` in a permanent location before installing autostart, for example `%LOCALAPPDATA%\Programs\Lumen\lumen.exe`. Autostart records the absolute path of the exe used when `install` runs; if you move the exe later, run `install` again.

```powershell
cd <your-clone-directory>
cargo build --release
$dir = "$env:LOCALAPPDATA\Programs\Lumen"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item .\target\release\lumen.exe "$dir\lumen.exe" -Force
```

This produces `target\release\lumen.exe` and copies it to `%LOCALAPPDATA%\Programs\Lumen\lumen.exe`. The rest of this document uses `lumen.exe` / `<path>\lumen.exe` for that permanent copy; if the directory is on `PATH`, you can simply write `lumen`.

> **Development environment note:** under restrictive policies (for example EDR/enterprise policy), a locally built unsigned program run from a restricted source directory may be denied writes to `%APPDATA%` or the registry. Copying `lumen.exe` to a LocalAppData location such as `%LOCALAPPDATA%\Programs\Lumen` works. If you see access-denied errors, use the LocalAppData copy rather than retrying in the source directory.

### 3. Real Hardware: Recommended Install (Administrator Terminal)

```powershell
<path>\lumen.exe install --openrgb-path "C:\OpenRGB\OpenRGB.exe"
```

For the suggested default location:

```powershell
& "$env:LOCALAPPDATA\Programs\Lumen\lumen.exe" install --openrgb-path "C:\OpenRGB\OpenRGB.exe"
```

What it does:

- On first run, creates `%APPDATA%\Lumen\config.toml` with two daily schedules (`23:30` off, `07:00` on), global color `#4FC3F7`, brightness 80, and the default controlled categories `Mainboard / Case / Case Fan / Strip / Power Supply / Cooler`. Existing configs keep their schedules, takeover policy, and per-device schemes; only OpenRGB backend fields are updated.
- Writes `backend.kind = "openrgb"`, `backend.manage_server = true`, and `backend.executable = <full path to OpenRGB.exe>`. `host` stays local; selecting the exe in the GUI also resets `host` to `127.0.0.1`.
- Installs logon autostart. From an administrator terminal Lumen first creates the **highest-privilege scheduled task** `Lumen Lighting Daemon`; if task creation fails it falls back to the **current-user HKCU Run value** (no admin needed, but OpenRGB may not be able to access USB lighting; the output says to rerun `install` as administrator). A successful task registration removes any old HKCU Run value to avoid double startup.
- Immediately starts Lumen minimized in the tray as `lumen.exe --config <config> gui --minimized`. No browser opens; Lumen starts and supervises OpenRGB in the background.
- No `.bat` / `.ps1` scripts are installed. Uninstalling does not remove OpenRGB.

From an ordinary terminal the same command usually cannot create a highest-privilege task; Lumen falls back to `HKCU\...\Run` and prints: if OpenRGB cannot detect USB lighting, rerun `lumen install` as administrator to upgrade the task.

### 4. No Hardware: Demo Mode

Double-click or run `lumen.exe`:

```powershell
& "$env:LOCALAPPDATA\Programs\Lumen\lumen.exe"
```

- If `%APPDATA%\Lumen\config.toml` does **not** exist, Lumen creates a Mock demo config (`backend.kind = "mock"`) and opens the native window. The mainboard (24 LEDs) and case fan (48 LEDs) are controlled by default (72 LEDs); the RAM stick (10 LEDs) is visible but off by default and can be enabled in Devices.
- If a config exists, Lumen uses it; if an instance is already running (including an older-port instance after a hot port edit), Lumen asks the existing instance to show its window and exits.
- You can also run `lumen.exe install --demo` to register autostart with the demo backend. `--demo` and `--openrgb-path` are mutually exclusive.

After first-run demo config creation, select OpenRGB.exe in the window to switch to real hardware, or switch back to demo; changes are written to `config.toml`. With real devices, the default categories (six kinds) still apply; devices such as a GPU, RAM, keyboard, or controller are only written after you enable their individual takeover in the Devices page.

### 5. Day-to-Day Use

- **Open/show the window:** double-click `lumen.exe`, or run `lumen.exe open` (shows the running tray instance; starts a visible window if none is running).
- **Close the window:** sends Lumen to the system tray and keeps scheduling/lighting active; on Windows it minimizes the window and marks it as a tool window, so the taskbar and Alt-Tab do not show Lumen. Click the tray icon, choose Show Lumen, or run `lumen.exe open` to restore the window and taskbar icon. To really quit, choose Exit in the tray or run `lumen.exe stop` / `lumen.exe uninstall`.
- **Status:** `lumen.exe status` (or `--json`).
- **Quit and remove autostart:** `lumen.exe uninstall` keeps config, state, and logs, and does not remove OpenRGB or the exe.
- Tray right-click menu: Show Lumen, separator, Turn On, Turn Off, Restore Auto, separator, Exit. Left-click or double-click the tray icon also shows the window.

## Native Desktop Window and System Tray

Lumen's main UI is a native Windows desktop utility window (see the overview screenshot at the top, “Native overview — real OpenRGB backend, mainboard only by default”, and the isolated-instance Devices screenshot below). Its default title is `Lumen · 机箱灯光管家` and its initial size is about 1080×720 (minimum 900×600). The interface is drawn with egui in a WinUI 3 / Fluent style: rounded cards, pill ToggleSwitches, sliders, segmented buttons, badges, and InfoBars. It uses system fonts (Segoe UI and Microsoft YaHei first on Windows), requires no extra runtime, and does not use an embedded browser or WebView.

**Layout and Theme**

- The left side is a custom `NavigationView`-style sidebar (208 px normally, a 64 px icon rail on narrow screens): Lumen logo and name at the top, four pages (Overview / Schedule / Devices / Logs), and at the bottom daemon/sync badges, version, and local API port `127.0.0.1:<port>`.
- The header shows the page title and subtitle, a backend status chip (Demo mode / `<backend>` connected / Backend not connected; click it to open Devices), and a light/dark theme button.
- The theme follows the system at startup. The button toggles light/dark manually; after a manual toggle Lumen stops following the system for the rest of the run (the choice is not persisted).
- InfoBars may appear for errors (dismissible), a running background task, or a success notice that disappears after about 6 seconds.

**The Four Pages**

1. **Overview** (default)
   - **Actual lighting status** card: a painted light preview (color/brightness aware; grey when off), heading “Lights on / Lights off”, current brightness and color, mode badge (Auto / Manual override), and sync badge (In sync / Syncing… / Backend disconnected). Below is the **Turn lights on** ToggleSwitch (manual power, reflects `desired_on`); in manual override a **Restore Auto** button appears. A hint at the right explains whether automatic or manual control is active.
   - **Brightness** and **Color** cards: these are the **global** brightness and **global** color and apply only to controlled devices whose scheme is Inherit; they never overwrite custom devices. Brightness is a 1–100 slider committed when released/clicked; while lights are off it says changes take effect at the next on. Nine preset swatches (Blue, Cyan, Green, Amber, Orange, Red, Magenta, Purple, Warm White) apply immediately. The Custom field accepts `#RRGGBB` and applies via the button or Enter; invalid input shows an inline error.
   - **Next schedule**: next trigger time, on/off badge, rule name, localized date and countdown. With no enabled rules it shows “Default on” and an “Add rule” shortcut.
   - **Rule preview**: the first four rules (time, action dot, name, Next / Disabled tags). Click a row or “View all” to open Schedule.
   - **Runtime environment**: backend label and demo/real, endpoint, controlled/total devices and LED count, uptime, local API address.
2. **Schedule**
   - **Rules** card: time, name, on/off badge, repeated weekdays, and a Next tag (the next rule is highlighted). Each row has an enable/disable ToggleSwitch and a delete button. The UI currently supports adding, enabling/disabling, and deleting rules; it does not edit an existing rule in place or reorder rules.
   - **Add rule** card: name (up to 40 characters), action segment (Turn On / Turn Off), 24-hour `HH:MM` time field, seven weekday chips (Mon–Sun) with Every day / Weekdays / Weekend presets, an “Enable after adding” switch, an error InfoBar, and an Add Rule primary button (Enter in the name/time fields also submits). Validation errors appear in the form; success clears the name and refreshes the list.
3. **Devices** (per-device takeover and independent lighting schemes)

   ![Devices page — per-device takeover and schemes (isolated test instance, demo data)](docs/screenshot-devices.png)

   *Devices page illustration from an isolated test instance (demo state): mainboard inherits global, case fan keep-off, RAM custom `#FF8800` at 55%.*

   - The top InfoBar explains the default policy: only Mainboard, Case, Case Fan, Strip, Power Supply, and Cooler lighting is controlled by default; GPUs, RAM, keyboards, controllers, and other devices can be enabled individually below and assigned a scheme.
   - In Mock demo mode, a warning InfoBar “Demo mode” appears with a **Choose OpenRGB.exe…** button (`rfd` file dialog titled “选择 OpenRGB.exe”, filtered to `.exe`) and, if `resolve_openrgb_executable("")` finds one, a **Use detected OpenRGB** shortcut, plus the detected path or a not-found hint.
   - Real backend errors show an error InfoBar; a not-yet-connected backend without an error shows “Connecting to backend”.
   - **Backend connection** card: status badge (Demo / Connected / Not connected), **Refresh devices** button (background `refresh_now`), and, for a real backend, **Switch to demo mode** (which first asks for confirmation in an InfoBar “Switch to demo mode?” with Confirm / Cancel). Fields: backend type, service endpoint, supervision state (Not needed for demo / Supervised by Lumen, OpenRGB PID N / Supervised, waiting for OpenRGB / Not supervised, external OpenRGB Server), controlled/total devices and LED count (computed from `devices[]`, e.g. “2 / 3 devices controlled · 72 LEDs”), and config file path.
   - **Lighting devices** section: heading, subtitle “Controlled devices output their own schemes; devices not included receive no lighting commands from Lumen.”, and a pill “X of Y devices controlled · N LEDs”. Devices are shown as a vertically scrollable list of cards, one per device:
     - **Not included:** icon, name, `vendor · kind · N LEDs`, a **Takeover** ToggleSwitch on the right, an “Not included” badge, and the hint “Not under takeover: Lumen will not write lighting commands to this device. Turn on Takeover to include it and optionally give it its own scheme.” Turning takeover off only stops writes; it does not paint the device black.
     - **Controlled:** a “Controlled” badge; below a divider, **Lighting scheme** segmented buttons **Inherit / Custom / Keep off** and a “Currently effective: …” summary (global color/brightness, this device's custom values, or the keep-off explanation).
       - Clicking **Inherit** or **Keep off** immediately starts a background Core call `set_device_scheme_at(device_name, mode, None, None, now)`; on success the local draft is cleared and the card is rebuilt from Core.
       - Clicking **Custom** only changes a local draft (`selected_mode`); it does not write Core yet. The custom editor shows nine preset swatches, a `#RRGGBB` input with a color preview chip, an **Apply scheme** primary button (plus **Cancel** when the currently effective scheme is not Custom), a 1–100 brightness slider labelled “applies only to this device”, and an error InfoBar. Until applied, a warning says “Custom scheme not applied yet: choose a color and brightness, then click Apply scheme to switch this device to Custom.” Apply validates `#RRGGBB` and starts `set_device_scheme_at(name, Custom, Some(hex), Some(brightness), now)` in the background; success reports “Applied custom scheme: #XXXXXX · N%”.
     - **Draft synchronization:** a `DeviceDraft` per device stores `selected_mode`, color text, brightness, `dirty`, the last Core seed, and an error. `sync_device_drafts` keeps drafts only for currently controlled devices; clean drafts follow the latest Core state, while drafts being edited or awaiting Apply are not overwritten by the ~220 ms status polling. Removing takeover drops that device's draft. On success `poll_task` drops the pending device's draft and rebuilds from Core; on failure the draft and error are kept for correction and retry.
     - **Background execution:** the Takeover Toggle (`set_device_enabled_at`), scheme switches, and Apply scheme all run on a background `lumen-gui-task` thread via `spawn_task`; `busy` is set, all device-card controls are disabled, and a progress InfoBar is shown. In Core these operations only rebuild the backend object and immediately re-apply lighting; the supervised OpenRGB process keeps running.
   - An empty device list shows “No devices found” with a demo/real-backend hint.
4. **Logs**: the “Recent logs” card shows up to 80 entries (`time` + `message`, newest first) in a scrollable view.

**System Tray**

- Right-click menu: **Show Lumen**, separator, **Turn On**, **Turn Off**, **Restore Auto**, separator, **Exit**. Left-click or double-click the tray icon also shows the window. Tooltip: `Lumen · 机箱灯光管家`.
- **Closing the window (X)** sends Lumen to the system tray instead of exiting. On Windows, Lumen switches the window to a **tool window + minimized** state (`WS_EX_TOOLWINDOW`, no `WS_EX_APPWINDOW`): the taskbar and Alt-Tab no longer show Lumen, only the tray icon remains, while scheduling and tray actions keep working. The window is not truly hidden, so wgpu/DX12 stops spinning and CPU stays idle (see [Performance and Resource Usage](#performance-and-resource-usage)).
- Clicking the tray icon, choosing Show Lumen, calling `/api/gui/show`, or running `lumen.exe open` restores `WS_EX_APPWINDOW`, calls `SW_RESTORE`/`SW_SHOW`, brings the window to the foreground, and makes the taskbar icon reappear. To really quit, use tray Exit, `lumen.exe stop`, or `lumen.exe uninstall`.
- Tray events are polled by a dedicated `lumen-tray-worker` thread every 60 ms. Native minimize/style changes, working-set trimming, and show/quit requests are executed on that worker, not on the egui UI thread, to avoid re-entering the winit window procedure and deadlocking.
- If creating the tray fails, Lumen shows the window normally and reports in the window that closing it will exit directly, so it never leaves an invisible process.

**Backend Switching and Responsiveness**

- Selecting `OpenRGB.exe` in Devices runs on a background thread so the window stays responsive: it checks the file, saves `kind=openrgb`, `host=127.0.0.1`, `manage_server=true`, `executable=<path>`, forces a sync, and lets Lumen start/connect to OpenRGB. A newly launched OpenRGB may take a few seconds before device discovery completes; click Refresh devices afterwards if needed.
- Switching back to demo mode asks for confirmation, sets `kind=mock`, and terminates the OpenRGB child that Lumen itself started. You can switch to OpenRGB.exe again at any time. Switching backends only updates config; it does **not** install autostart.
- Refresh, backend switching, device takeover/scheme switches, and Apply custom scheme run on background threads with controls disabled and a progress InfoBar. Power, global brightness/color, and schedule edits run briefly on the window thread under the Core lock. When visible, status is refreshed about every 220 ms.
- Changing only takeover rules or per-device schemes never terminates or restarts the supervised OpenRGB process; only connection/process fields or a Mock/OpenRGB switch trigger that path.

## Performance and Resource Usage

Because Lumen is a tray-resident utility, CPU usage and resident physical memory (Working Set) in the tray state received specific attention.

### Fixing Tray CPU Spin and Trimming the Working Set

- **Old problem:** The first implementation hid the window with `ViewportCommand::Visible(false)`. Under `wgpu`/DX12 on the test machine, the hidden window kept repainting: the tray state consumed about one full CPU core (5.02 s of CPU time in 5 s) while Working Set stayed around 367 MB.
- **New Windows behavior:** Closing the window no longer truly hides it; it becomes “minimized + tool window”. On `close_requested`, the UI thread only sends `CancelClose` and sets the atomic `hide_request`; the tray worker thread (outside the egui update loop) then:
  1. changes the extended window style to `WS_EX_TOOLWINDOW` (clearing `WS_EX_APPWINDOW`) so the window leaves the taskbar and Alt-Tab;
  2. calls `ShowWindow(SW_MINIMIZE)` so `wgpu`/DX12 stops repainting;
  3. waits about 120 ms, then calls `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)` to trim the working set.
- **Why the worker must do it:** Calling native `ShowWindow`/`SetWindowLongPtr` directly inside egui `update` re-enters the winit window procedure and freezes the UI thread (observed as a non-responding process). The UI thread therefore only sets atomic flags; all native enter-tray, restore, and trim operations run in `lumen-tray-worker`.
- **Restoring:** Clicking the tray icon, choosing Show Lumen, calling `/api/gui/show`, or `lumen open` makes the worker restore `WS_EX_APPWINDOW` (clearing `WS_EX_TOOLWINDOW`), call `SW_RESTORE`/`SW_SHOW`, bring the window to the foreground, and send `ViewportCommand::Visible(true)` plus `Focus` so winit's visibility cache is synchronized and the taskbar icon returns. When quitting while in the tray state, Lumen first restores the window and synchronizes eframe's visible flag, then posts `WM_CLOSE`, so the hidden-from-paint window still processes the close request.
- **`--minimized` startup:** Lumen no longer creates the window hidden with `with_visible(!minimized)`. It always creates the window normally, then the first frame asks the tray worker to put it into the tray. If creating the tray fails, the window stays visible.
- **Startup trim:** About 3 seconds after process start, once the window and `wgpu` are initialized, the tray worker trims the working set once more; even a directly visible window stays at tens of MB of resident physical memory.

### Measurements (Working Set)

Environment: final release build (Windows x64, `wgpu` DX12), 4K desktop, OpenRGB 1.1; figures from Task Manager / Working Set.

| State | Before optimization | After optimization |
| --- | --- | --- |
| Freshly started visible window (~8 s later) | WS ≈ 367 MB; private ≈ 408 MB | WS ≈ 14 MB |
| Closed to tray | CPU ≈ one full core (5.02 s CPU in 5 s); WS ≈ 367 MB | WS ≈ 2 MB; 0.02 s CPU in 4 s (≈ 0.5% of one core) |
| Reopened from tray | — | WS ≈ 26 MB; CPU ≈ 0.02 s per 4 s |
| Stability | — | Process stable; window renders normally (verified by screenshot) |

For reference in the same environment, the OpenRGB process had WS ≈ 33 MB and private ≈ 10.7 MB. The final Windows x64 release is 12,308,480 bytes with SHA-256 `9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`.

### How to Read These Numbers

- CPU figures are **percent of one core**, not whole-machine CPU usage. Different GPUs/drivers, desktop resolution/refresh rate, Windows versions, window contents, and lighting state will produce different numbers.
- **A much smaller Working Set (resident physical memory) does not mean private commit shrank.** In the tray state, Lumen's private commit / Commit size remains about **400 MB**, mostly reserved by `wgpu`/DX12 and the GPU driver/render stack. That is virtual commit and driver reservation, not resident physical memory. Task Manager's “Commit size” will still show roughly 400 MB; this is expected. Do **not** read “WS ≈ 2 MB” as “total memory is only 2 MB” or “private memory dropped to 2 MB”.
- Trimming the working set only pages out/reclaims pages that are not currently needed. Reopening the window faults them back in on demand, so WS rises again (≈ 26 MB measured).
- These optimizations and measurements apply to the Windows `wgpu`/DX12 path. Linux/macOS keep the viewport-hide fallback (Win32 enter-tray and trim functions are no-ops there) and have not been measured equivalently.

## CLI Reference (Advanced)

Daily use does not require the command line. The following commands are for troubleshooting, scripting, and fine control. Every subcommand accepts the global option `--config <FILE>`:

```powershell
lumen.exe --config D:\LumenData\config.toml status
```

- Default config path on Windows: `%APPDATA%\Lumen\config.toml`. `state.json` and `daemon.log` live in the **same directory as the config file**.
- `LUMEN_HOME` specifies the config directory (`config.toml`, `state.json`, `daemon.log` inside it). Precedence: explicit `--config` > `LUMEN_HOME` > system default (Windows `%APPDATA%\Lumen`; Linux `$XDG_CONFIG_HOME/lumen` or `~/.config/lumen`).
- With a custom config, every CLI command and the tray/autostart process must use the same `--config` (or the same persistent `LUMEN_HOME`). The autostart command written by `lumen install` already contains the absolute config path.
- The CLI only connects to the running instance on `127.0.0.1`. If the config is temporarily invalid or `server.port` was hot-edited without a restart, control commands find the live instance via `resolve_running_port` (configured port first, then `state.json.http_port`).

| Command | Purpose | Notes |
| --- | --- | --- |
| `lumen.exe` (no subcommand) | Open the native window | Same as `gui`. First run with no config creates a Mock demo config. If an instance is already running (including a pre-hot-port instance on an old port), it only asks that instance to show its window and exits. |
| `lumen.exe gui [--minimized]` | Start the native window | With an existing instance, shows it and exits. Otherwise `--minimized` creates the window normally, then the first frame has the tray worker minimize it into the tray as a tool window (if the tray fails, the window stays visible). |
| `lumen.exe open` | Show the desktop window | No options (no `--no-open`, no `web` alias). If running, posts `/api/gui/show`; if not, starts a visible window. If the background instance is headless `daemon`, reports an error and asks you to `lumen stop` first. |
| `lumen.exe init [--demo] [--force]` | Only create a config file | Does not start the UI/backend or install autostart. Keeps an existing file unless `--force`; `--demo` writes the Mock backend. |
| `lumen.exe install [--openrgb-path <PATH>] [--demo] [--no-start]` | One-step install | Creates/updates config, installs autostart, and unless `--no-start` starts minimized to the tray (`gui --minimized`). No `--no-open`. `--openrgb` is an alias of `--openrgb-path`. |
| `lumen.exe uninstall` | Quit and remove autostart | Stops the running UI/background service; removes both the HKCU Run value and the scheduled task if present; keeps config, state, and logs; does not guarantee closing OpenRGB. |
| `lumen.exe start` | Start in the background tray | Starts with `gui --minimized` and sends it to the tray (minimized tool window); no browser; reuses a running instance. Show the window with `lumen open` or the tray icon. |
| `lumen.exe stop` | Quit Lumen | Posts `/api/shutdown`, so window, tray, background API, and scheduler exit together; does not terminate supervised OpenRGB. |
| `lumen.exe restart` | Restart Lumen | `stop` then `start` (tray-resident, no window shown). Use after changing the server port. |
| `lumen.exe status [--json]` | Show status | The instance must be running. `--json` outputs machine-readable JSON and adds `autostart`. |
| `lumen.exe daemon` | Run a **headless** foreground daemon | Advanced server/debug use only; no window or tray. In this mode `/api/gui/show` returns `409`. Daily desktop use: run `lumen.exe` instead. |
| `lumen.exe on` / `lumen.exe off` | Manual global on / off | Instance must be running. If the requested state differs from the current automatic target, manual override starts and lasts until the next scheduled point truly arrives. Global on colors each controlled device by its own scheme; global off makes all controlled LEDs black (including Custom and Keep-off devices). |
| `lumen.exe toggle` | Toggle global power | Flips from the last successfully applied state. |
| `lumen.exe auto` | End manual override, restore Auto | Immediately syncs to the current schedule result; does not reset global or per-device color/brightness/schemes. |
| `lumen.exe brightness <1-100>` | Set **global** brightness | Writes `[lighting]`; affects only Inherit controlled devices, never overwrites custom schemes. Applies immediately when on; saved for next on when off. |
| `lumen.exe color <#RRGGBB>` | Set **global** static color | `#` optional, e.g. `lumen.exe color "#FF8800"`; saved uppercase; affects only Inherit controlled devices, never overwrites custom schemes. Saved for next on when off. |
| `lumen.exe devices` | List discovered devices, takeover state, and scheme | Columns: Status / LEDs / Scheme / Kind / Vendor / Device. Controlled devices show Inherit, Custom `#XXXXXX N%`, or Keep off; uncontrolled devices show `-`. **Connects to the backend directly**, not through the running instance. OpenRGB must be running (with supervision, start `lumen.exe` / `lumen.exe start`, or launch OpenRGB manually). |
| `lumen.exe schedule list` | List schedule rules | Reads from the running instance if present; otherwise prints config contents. |
| `lumen.exe schedule add --name <NAME> --action <on or off> --at <HH:MM> [--days <...>]` | Add an enabled rule | `--days` defaults to `all`; accepts `all` / `weekdays` / `weekend` or comma-separated `mon,tue,wed,thu,fri,sat,sun`. Duplicate weekdays are rejected. |
| `lumen.exe schedule remove <NAME>` | Delete a rule by name | Case-insensitive name match. |
| `lumen.exe schedule enable <NAME>` | Enable a rule | Same name matching. |
| `lumen.exe schedule disable <NAME>` | Disable a rule | Same; disabled rules are ignored by evaluation. |

Notes: `schedule add/remove/enable/disable` edit `config.toml` directly when no live instance exists (and say “takes effect on next start”); with a live instance they go through the API immediately. `on/off/toggle/auto/brightness/color/status` report “daemon not running or unreachable” without a live instance; start Lumen with `lumen.exe`, `lumen.exe open`, or `lumen.exe start`.

Per-device takeover and schemes are currently changed in the GUI Devices page or by editing `[[backend.device_settings]]`; the CLI exposes final state through `lumen devices` and `status --json` (`devices[]` with `selected`, `scheme`, `scheme_color`, `scheme_brightness`).

Examples:

```powershell
lumen.exe schedule add --name "Good night" --action off --at 23:30 --days weekdays
lumen.exe schedule add --name "Weekend morning" --action on --at 09:00 --days weekend
lumen.exe schedule list
lumen.exe schedule disable "Good night"
lumen.exe schedule enable "Good night"
lumen.exe schedule remove "Good night"
lumen.exe status --json
```


## Timing Semantics and Manual Override

### The Most Recent Scheduled Point Decides the Current State

- Each enabled rule triggers once at its local `HH:MM` on the selected weekdays. Lumen uses the **system local time**; there is no separate timezone setting.
- The automatic target at any moment is the action of the **most recent enabled trigger at or before now**. If no trigger has occurred yet (no rules or all disabled), Auto defaults to **on**.
- Default rules are daily `23:30` off and `07:00` on, so overnight behavior is natural: off from `23:30`, on from the next `07:00`. No separate end time is needed.
- Boundaries are inclusive: at `23:30:00` the target is already off; at `07:00:00` it is already on.
- **An on/off conflict in the same minute resolves to off.** If both an on and an off rule are enabled at `23:30`, the result is off.

Example with the default two daily rules:

| Local time | Automatic target | Reason |
| --- | --- | --- |
| `23:29` | On | Most recent trigger is `07:00` on (today or yesterday) |
| `23:30` | Off | Most recent trigger is today's `23:30` off |
| Next day `02:00` | Off | Most recent trigger is still yesterday's `23:30` off |
| Next day `07:00` | On | Most recent trigger is today's `07:00` on |

### Weekday / Weekend Example

These three rules mean “off every day at 23:30; on at 07:00 on weekdays and at 09:00 on weekends”:

```toml
[[schedules]]
name = "Night off"
action = "off"
at = "23:30"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
enabled = true

[[schedules]]
name = "Weekday on"
action = "on"
at = "07:00"
days = ["mon", "tue", "wed", "thu", "fri"]
enabled = true

[[schedules]]
name = "Weekend on"
action = "on"
at = "09:00"
days = ["sat", "sun"]
enabled = true
```

Following “the most recent trigger at or before now”: Friday `23:30` off → Saturday `09:00` on → Saturday `23:30` off → Sunday `09:00` on → Sunday `23:30` off → Monday `07:00` on.

> **Common trap:** with only two **weekday-only** rules (weekday `23:30` off and weekday `07:00` on), Friday `23:30` turns off and there is no enabled trigger over the weekend, so the most recent trigger remains Friday's off. Lights stay **off until Monday `07:00`**; they do not automatically light up on the weekend. To stay lit or turn on later on weekends, schedule weekend on/off rules (for example weekend `09:00` on above).

### Sleep, Shutdown, and Catch-Up

- The scheduler wakes every **300 ms**; there is no separate timer thread and **no OS sleep/wake notification integration**. Lumen does not execute while the PC sleeps, hibernates, or is off.
- After wake or startup, Lumen catches up in one step using “the most recent trigger that has already occurred”; it does not replay intermediate events. With the default rules and sleep at `23:00`:
  - wake at `02:00` → the most recent trigger is `23:30` off, so lights turn off;
  - wake at `09:00` → the most recent trigger is `07:00` on, so lights stay on.
- Startup runs an immediate “startup sync” that puts hardware into the expected current state. If scheduled points passed while Lumen was not running, it catches up to the most recent one and logs it (more than 15 seconds late is marked “caught-up missed schedule” in Chinese).

### Manual Override: Ends Only at a Real Scheduled Arrival

- `lumen.exe on` / `off` / `toggle`, the Overview power switch, and tray Turn On/Off are manual power commands. If the requested state differs from the **current automatic target**, Lumen enters **manual override** (`mode = "manual"`, `override = "on"` or `"off"`); if it is the same, Lumen stays in or returns to Auto.
- Manual override applies immediately and persists until the next scheduled point **actually arrives**. On arrival, override is cleared, the scheduled action is applied, and Lumen returns to Auto (even if the scheduled action equals the manual state). `lumen.exe auto`, **Restore Auto** in the window, or **Restore Auto** in the tray clears it immediately and syncs to the automatic target.
- **Editing rules never clears manual override.** Lumen persists `last_tick_at`, the previous evaluation time. A trigger counts as a real arrival only when its time falls after `last_tick_at` and at or before the current time, among enabled rules. Adding, deleting, enabling/disabling, renaming, retiming, changing the weekdays/action, or reordering rules does not end override even if the “most recent point” identity changes.
  - Example: after switching lights off manually at `22:05`, add a daily `12:00` on rule (today's `12:00` already passed). Editing is not an arrival: lights stay manually off; only when **tomorrow's `12:00`** actually arrives does manual override end and the light turn on.
  - When not in manual override, editing rules immediately updates the automatic target from the new schedule (and does not mislabel the edit as a scheduled trigger).
- Manual override is persisted in `state.json`. Across a Lumen restart: if an enabled trigger time passed while Lumen was not running, startup treats it as a real arrival, ends override, and catches up to the latest point; if no trigger passed, manual override survives the restart.
- Brightness/color changes are not power manual override: they update config and do not change `mode`. While lights are off they are saved and take effect at the next on.
- Manual off also works when there are **no enabled rules** (Auto target is on, so off enters manual override). It lasts until `lumen auto` or an enabled rule's time actually arrives.

## Configuration

Default path: `%APPDATA%\Lumen\config.toml` on Windows. Generate a default with `lumen.exe init --demo`, or copy [config.example.toml](config.example.toml). The following fields correspond to `src/config.rs`; there are four top-level parts.

### `[server]`

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `port` | integer | `47821` | Local internal API port. Cannot be `0`; binds `127.0.0.1` only and serves the native UI's background thread plus the CLI. |

### `[backend]`

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `kind` | string | `"openrgb"` | `"openrgb"` controls real devices through OpenRGB SDK; `"mock"` uses built-in demo devices. |
| `host` | string | `"127.0.0.1"` | OpenRGB SDK Server host; cannot be empty. Supervision works only for `127.0.0.1`, `localhost`, or `::1`; remote OpenRGB must run on its own. Selecting OpenRGB.exe in the GUI resets `host` to `127.0.0.1`. |
| `port` | integer | `6742` | OpenRGB SDK Server port; cannot be `0`. |
| `include` | string array | `[]` | Wildcard whitelist matched against device name or `"vendor name"`. OR-ed with `include_kinds`; only when `include` **and** `include_kinds` are both empty does it mean all devices. |
| `include_kinds` | string array | `["主板", "机箱", "机箱风扇", "灯带", "电源", "散热器"]` | Device categories to control by default (localized Chinese kind names produced from OpenRGB device types; case-insensitive; empty strings rejected). Older configs missing this field receive the six defaults. |
| `exclude` | string array | `[]` | Wildcard blacklist matched against device name or `"vendor name"`. Takes precedence over `include` and `include_kinds`; an explicit per-device `enabled` can still override it. |
| `manage_server` | boolean | `false` | Let Lumen start and supervise local OpenRGB. Set to `true` by `install --openrgb-path` or by selecting OpenRGB.exe in the GUI. Local hosts only. |
| `executable` | string | `""` | Full path to `OpenRGB.exe`. When empty Lumen searches `PATH`, its own directory, an `OpenRGB/` subdirectory, and common install locations; if set to a missing file it does **not** fall back to searching. |
| `server_args` | string array | `["--server"]` | Arguments passed when Lumen starts OpenRGB. An empty array also falls back to `--server`. **Do not add `--no-gui`:** OpenRGB 1.1 on Windows exits with code -1 after about 9 seconds when `--no-gui` is passed; `--server` alone runs stably without a GUI. |
| `device_settings` | array of tables | `[]` | Per-device takeover overrides and lighting schemes; written as `[[backend.device_settings]]`. Fields below. |

Device filtering and takeover order:

- `*` matches any sequence and `?` matches one character, case-insensitively. `include`, `exclude`, and `device_settings.key` all try matching both the **device name** and `"vendor name"` (one space). For example `"*aura*"` can match `ASUS Aura Addressable`, while writing the full `vendor name` restricts the match to that vendor.
- Category names come from OpenRGB device-type mapping: `0→Mainboard`, `1→RAM`, `2→GPU`, `3→Cooler`, `4→LED Strip`, `5→Keyboard`, `6→Mouse`, `7→Headset`, `8→RAM Stick`, `9→Game Controller`, `12→Case`, `13→Power Supply`, `14→Monitor`, `15→Laptop`, `16→Case Fan`, anything else → `Other RGB Device`. The config uses the Chinese labels (`主板`, `内存`, `显卡`, `散热器`, `灯带`, `键盘`, `鼠标`, `耳机`, `内存条`, `游戏手柄`, `机箱`, `电源`, `显示器`, `笔记本`, `机箱风扇`, `其他 RGB 设备`). Use the kind shown in the GUI or `lumen devices`.
- Global filtering: `included = (include and include_kinds are both empty) OR any include match OR kind matches include_kinds`; `excluded = any exclude match`; `base = included && !excluded`. Then `[[backend.device_settings]]`'s `enabled` has the final say: `true` forces takeover (even if excluded or the kind is not selected), `false` forces exclusion (even if the default kinds or `include` would match), and omission follows `base`. So `exclude` outranks `include`/`include_kinds`, but an explicit per-device `enabled` outranks all three.
- Defaults are `include = []` and `include_kinds = ["主板","机箱","机箱风扇","灯带","电源","散热器"]`, so only chassis/mainboard-class lighting is controlled. GPUs, RAM, keyboards, mice, and controllers still appear in the device list but are not written. To control all devices, set `include_kinds = []` and keep `include = []`; for a name-only whitelist, set `include_kinds = []` and provide `include`.
- **Devices without a `Direct` or per-LED (`Per-LED`) mode must be excluded or have takeover disabled** (`exclude`, `enabled=false`, or turning off Takeover in the GUI). Before writing, Lumen checks every controlled device — including devices with scheme `off`. If any lacks a directly controllable mode, the entire write fails and no device is written; the log/status names the device. The OpenRGB backend prefers a mode named `Direct` (case-insensitive), otherwise the first mode with the per-LED color flag.
- Turning takeover off only makes Lumen **stop writing** to that device; it does not paint it black. To keep a device dark while Lumen still manages it, leave it controlled and choose scheme `off`. Examples: `include = ["*ASUS*"]` adds devices whose names contain ASUS (default kinds still apply unless `include_kinds = []`); `exclude = ["*键盘*"]` (or `"*Keyboard*"` for English names) excludes keyboards; `exclude = ["*Trident*"]` excludes specific RAM sticks.

### `[[backend.device_settings]]` (Per-Device Takeover and Independent Schemes, Repeatable)

Each table entry overrides one device (or a wildcard group). In TOML it lives under `[backend]` (the example puts it before `[lighting]`):

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `key` | string | required | Match key: device name or `vendor name`, case-insensitive, supporting `*`/`?`. After trimming it must be non-empty, at most 160 characters, and unique case-insensitively. **Exact matches outrank wildcards**; within a match class, the first in config order wins. The GUI writes exact device-name keys. |
| `enabled` | boolean | omitted | `true` forces takeover (overrides `include`/`include_kinds`/`exclude`); `false` forces no takeover; omitted follows global filtering. |
| `mode` | string | `"inherit"` | `"inherit"` uses global color/brightness; `"custom"` uses this device's `color` and `brightness`; `"off"` keeps it dark while the global light is on (global off still blacks every controlled device). |
| `color` | string | `"#4FC3F7"` | Custom color for this device, `#RRGGBB` or `RRGGBB`. Only used when `mode="custom"`, but must be valid in every mode. |
| `brightness` | integer | `80` | Custom brightness for this device, 1–100 inclusive. Only used when `mode="custom"`, but must be valid in every mode. |

Semantics and operations:

- A scheme applies only while the device is controlled (`selected=true`). Uncontrolled devices always report `inherit` with no custom color/brightness. `color`/`brightness` are validated even when `enabled=false` or `mode="off"`.
- **While the global frame is on:** `inherit` devices use global color/brightness; `custom` devices use their own color/brightness; `off` devices are written black. **When the global frame is off (scheduled off, manual off, `/api/power` off, tray off):** every controlled device, including `custom` and `off`, is written black. Keep-off only affects the on state; it does not block a global off.
- A custom scheme never modifies `[lighting]` and never affects other devices. Changing global color/brightness affects only `inherit` devices and never overwrites saved per-device `color`/`brightness`.
- Switching a device's Takeover or applying a scheme in the native Devices page writes an exact `device_settings` entry keyed by device name. A new entry gets `enabled=true`; its `mode` defaults to `inherit` when unspecified, and unspecified color/brightness copy the current global values. Existing entries keep fields that were not changed. You can then edit the table by hand; saving hot-reloads in about a second.
- Changing only `include`, `include_kinds`, `exclude`, or `device_settings` rebuilds the backend object in place and immediately re-applies; **it never stops or restarts the OpenRGB process**. Only connection/process fields (`kind`, `host`, `port`, `manage_server`, `executable`, `server_args`) or a Mock/OpenRGB switch terminate and rebuild Lumen's own OpenRGB child process.

Example:

```toml
# Opt a RAM stick in, with its own color and brightness
[[backend.device_settings]]
key = "演示内存条 · RGB"
enabled = true
mode = "custom"
color = "#FF8800"
brightness = 55

# Force a keyboard out of takeover even if include or a kind matches
[[backend.device_settings]]
key = "ExampleKeyboard*"
enabled = false
```

### `[lighting]`

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `color` | string | `"#4FC3F7"` | **Global** static color, `#RRGGBB` or `RRGGBB`, six hex digits. Used by controlled devices with scheme Inherit; all LEDs on one device share it. |
| `brightness` | integer | `80` | **Global** software brightness percentage, **1–100** inclusive, for Inherit devices. Lumen scales RGB as `(channel × brightness + 50) / 100`; `0` is invalid. Turn lights off with a schedule, `lumen off`, the GUI switch, or tray Turn Off. |

### `[[schedules]]` (Repeatable; One Table per Rule)

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | After trimming: non-empty, at most 40 characters, no control characters, unique case-insensitively (CLI/GUI reject duplicates). |
| `action` | string | required | `"on"` or `"off"`. |
| `at` | string | required | 24-hour `HH:MM` (e.g. `23:30`). Forms such as `7:00` are accepted; the CLI/GUI normalizes new rules to `07:00`. Two-digit hours are recommended. |
| `days` | string array | required | Weekdays, at least one and no duplicates: `mon`, `tue`, `wed`, `thu`, `fri`, `sat`, `sun`. Rules added via CLI/GUI/API are saved in Monday-to-Sunday order; do not write duplicates by hand. |
| `enabled` | boolean | `true` | Whether the rule is active. May be omitted (defaults to `true`); disabled rules stay in config but are ignored. |

Notes:

- `[[schedules]]` can appear multiple times. With no rules or all disabled, Auto defaults to on.
- Hand-edited `action`, `kind`, and `days` must use the lowercase values above; invalid enums, non-UTF-8 content, out-of-range numbers, duplicate names, empty weekdays, and similar errors are rejected.
- Unrecognized keys are not part of the config model; serde currently ignores unknown fields, so do not expect a typo in a key to fail. Check `daemon.log`, `lumen.exe status`, or the GUI after editing.
- `[[backend.device_settings]]` keys must be unique case-insensitively, `mode` accepts only `inherit`/`custom`/`off`, and `color`/`brightness` must be valid in every mode.
- Changing schedules, lighting, backends, or device schemes through the CLI, native GUI, or API rewrites the config as normalized TOML and **drops hand-written comments**.
- [config.example.toml](config.example.toml) includes the default six `include_kinds`, `server_args = ["--server"]`, and a commented `[[backend.device_settings]]` example. `lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` or GUI selection writes the real OpenRGB path automatically. If you copy the example and run OpenRGB yourself, set `manage_server = false`.

### Hot Reload and Port Changes

- The scheduler checks the config every 300 ms. To tolerate editors that save non-atomically: an empty or whitespace-only file is ignored and logged once; new content is accepted only after the **same hash is read twice in a row**. A manual save normally takes effect in about 1 second (two 300 ms polls plus processing).
- Invalid TOML, invalid UTF-8, or failed validation keeps the previous valid config running and logs the error once. The same bad content does not spam the log; fixing the file reloads automatically.
- If `backend` changes, only a change in **connection/process fields** (`kind`, `host`, `port`, `manage_server`, `executable`, `server_args`) or a Mock/OpenRGB switch makes hot reload terminate and reap the OpenRGB child that Lumen itself started, rebuild backend and supervisor, clear the device snapshot, and force a sync (externally started OpenRGB is untouched). Changing only device filters/schemes (`include`, `include_kinds`, `exclude`, `device_settings`) rebuilds the backend object in place and re-applies immediately; OpenRGB keeps running without a restart or interruption. Per-device takeover/scheme actions from the GUI use the same lightweight path.
- **`server.port` is special:** hot reload updates only the in-memory config and logs a notice; it does not migrate the listening socket. `status.port` always reports the actually bound port. Recommended: `lumen.exe stop`, edit `server.port`, then run `lumen.exe` (or `lumen.exe start`); alternatively run `lumen.exe restart` after editing.
- After a hot port edit, while the old process is still alive, `lumen.exe status` / `open` / `stop` / `restart` / `schedule` find the actual listening port through `resolve_running_port` (configured port or `state.json.http_port`). Double-clicking the exe or running `lumen.exe gui` brings up the existing window on the old port and never starts a second GUI/Core. `lumen.exe open`, when only an old-port instance is found, stops it and starts a visible window on the new configured port; `start`/`restart` likewise stop the old instance and start on the new port (tray-resident). Run `lumen.exe restart` (or stop and start again) to make the new `server.port` take effect; none of these paths leaves two instances controlling lighting.
## Background Operation and Autostart

### Windows: Scheduled Task First, HKCU Run Fallback

1. **Preferred:** `lumen install` tries to create the scheduled task `Lumen Lighting Daemon` with `schtasks.exe` (`/SC ONLOGON /RL HIGHEST /F`). Its action is:

   ```text
   "<absolute path to lumen.exe>" --config "<absolute path to config.toml>" gui --minimized
   ```

   Administrator privileges are needed to register `HIGHEST`; on success the admin terminal reports “highest privilege, can access USB lighting devices normally”. If an old HKCU Run value existed from an earlier ordinary install, registering the task removes it to avoid duplicate startup.
2. **Fallback:** if highest-privilege task creation fails and no task with that name exists, `lumen install` writes the current-user startup value directly through the Win32 Registry API: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value name `Lumen`, type `REG_SZ`, data equal to the quoted command above (no shell, no `reg.exe`). Ordinary privileges suffice; the output warns that OpenRGB may not see USB devices and that rerunning `lumen install` from an **administrator terminal** upgrades to the highest-privilege task.
3. **Existing ordinary task:** if the task exists but this attempt at creating a highest-privilege one fails, the existing task is kept and any duplicate Run value is removed; the output asks you to rerun `lumen install` as administrator to upgrade.
4. **Status:** `lumen status` / `lumen status --json` (`autostart`) checks the task first. If present it reports `Windows scheduled task (at logon)` and Highest/Normal privilege from the task output. Otherwise it checks the HKCU Run value and reports `Windows current-user startup (HKCU Run)` with ordinary privileges. If neither exists, autostart is not installed.
5. **Uninstall:** `lumen uninstall` stops Lumen via the actual port, then removes the HKCU Run value if present and the `Lumen Lighting Daemon` task if present. Any failure is collected into an error asking you to retry as administrator. A normal uninstall keeps config, state, and logs.

- Logon launches the **native desktop GUI process** (`gui --minimized`), not headless `daemon`: the window is created normally and then moved into the tray by the tray worker, so only the tray icon remains while scheduling and tray controls work.
- The autostart command uses absolute paths captured at `install` time. Move the exe or config and run `install` again.
- No `.bat` / `.ps1` scripts and no pre-login Windows service are installed; task/Run entries trigger only after user logon.
- If OpenRGB cannot see USB lighting: check whether `autostart.mechanism` in `lumen status --json` is HKCU Run. If so, rerun `lumen.exe install` in an **administrator terminal** for the same user (with an existing config you can rerun `install` directly, or pass `--openrgb-path` again) to upgrade to the highest-privilege task. When elevating, make sure the terminal still belongs to the same logged-in user.
- Current real-machine status: the task was successfully registered as `Lumen Lighting Daemon` with `State=Ready` and `RunLevel=Highest`, action `lumen.exe --config ... gui --minimized`, and the old HKCU Run value was removed automatically. **A logoff/logon autostart run has not yet been exercised.** The HKCU Run fallback was smoke-tested on a `%LOCALAPPDATA%` copy.

### Linux: systemd User Service

- On non-Windows builds, `lumen install` writes `$XDG_CONFIG_HOME/systemd/user/lumen.service` (default `~/.config/systemd/user/lumen.service`) with `After=graphical-session.target`, `ExecStart="<exe>" --config "<config>" gui --minimized`, `Restart=on-failure`, `RestartSec=3`, `WantedBy=default.target`, then runs `systemctl --user daemon-reload` and `systemctl --user enable --now lumen.service`.
- A working systemd user session and graphical session are required. If enable fails, Lumen asks you to check the user session and run `systemctl --user enable --now lumen.service` manually. Uninstall disables/stops the service, removes the unit, and reloads the daemon.
- As with Windows `--no-start`, Linux `lumen install --no-start` still runs `systemctl --user enable --now` and starts the service; `--no-start` only skips the extra spawn from Lumen itself.
- The Linux service has not been installed or validated on a real Linux machine in this round.

### What `lumen install` Does to Config

- Supplying both `--demo` and `--openrgb-path` is an error.
- Reads an existing config if present; otherwise uses `Config::initial(demo)` (two daily schedules, `#4FC3F7`, brightness 80, API port 47821, Mock or OpenRGB defaults).
- `--openrgb-path` checks the file exists, canonicalizes it, and sets `kind=openrgb`, `manage_server=true`, `executable=<absolute path>`; `--demo` only sets `kind=mock`.
- For a new config that needs OpenRGB without a path, Lumen searches PATH/common locations; if none is found it errors and suggests `--openrgb-path` or `--demo`. For an existing OpenRGB config with supervision enabled and an empty `executable`, it tries to fill the path.
- Validates and atomically saves config only if changed; installs autostart (returns an error on failure).
- Unless `--no-start`, ensures the background instance runs: reuses an existing instance (config changes hot-reload within ~1 second) or starts `gui --minimized` and waits for a health response whose PID matches the spawned child. `install` does not open a browser and does not require `lumen open` first.

### OpenRGB Lifecycle and Backoff

- With supervision enabled, Lumen starts `OpenRGB.exe --server` (or `backend.server_args`) when connecting fails. Launch/search failures and rapid child exits use **exponential backoff by consecutive failure count: 5 s → 10 s → 20 s → 40 s → 60 s (cap)**. A successful launch or healthy backend resets the failure count; a child that exits after running for at least 30 seconds is treated as a new failure and starts again from 5 seconds.
- Supervision applies only when `manage_server = true` and `host` is local (`127.0.0.1`, `localhost`, or `::1`). A remote host is never launched; Lumen logs an error instead.
- **Quitting or uninstalling Lumen does not terminate an OpenRGB process started by Lumen.** This keeps the current lighting state and avoids a sudden change if firmware/vendor software takes over. After closing the desktop app or running `lumen uninstall`, `OpenRGB.exe` may still be running in Task Manager; exit it manually if you want it gone.
- Switching to Demo, selecting a different OpenRGB path, changing `backend` connection/process fields via hot reload or commit, or `lumen install --demo` terminates and reaps the **currently owned** OpenRGB child. Externally started OpenRGB is never touched. Changing only device takeover/schemes does not restart OpenRGB.
- The default OpenRGB arguments are `["--server"]` (no longer `--no-gui`): on Windows, OpenRGB 1.1 with `--no-gui` exits abnormally (code -1) after about 9 seconds; `--server` alone runs stably as a headless server. In the current real deployment, OpenRGB 1.1 portable at `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe` runs under Lumen's supervision as `OpenRGB.exe --server`.

## Troubleshooting

### The Window Does Not Appear / Only the Tray Icon Shows / Cannot Show the Window

- Closing the window normally sends it to the tray: on Windows it becomes a minimized tool window, hidden from the taskbar and Alt-Tab, leaving only the tray icon. This is intentional. Left-click or double-click the tray icon, choose Show Lumen in the tray menu, or run `lumen.exe open` to restore the window and taskbar icon.
- `lumen install`, `lumen.exe start`, and logon autostart are tray-resident (`gui --minimized`) by design and do not pop a window. Lumen still creates the window normally, then the first frame asks the tray worker to minimize it into the tray. Click the tray or run `lumen open` to show it.
- If a command reports “a headless Lumen daemon is already running, unable to show the desktop window” or `POST /api/gui/show` returns `409`: the background instance was started as `lumen daemon`. Run `lumen.exe stop`, then run `lumen.exe` or `lumen.exe open` directly.
- If running from a restricted source directory gives access-denied errors writing `%APPDATA%` or the registry, or the window fails to start: copy `lumen.exe` to a LocalAppData location such as `%LOCALAPPDATA%\Programs\Lumen\lumen.exe` and run/install from there.
- If tray creation fails, `gui --minimized` falls back to showing the window so the program is never invisible; check `daemon.log` for startup errors.

### OpenRGB Not Found / Backend Stays Unhealthy

- Check `backend.ok` and `backend.error` with `lumen.exe status` or `lumen.exe status --json`; logs live in `%APPDATA%\Lumen\daemon.log` (next to the config when custom). The GUI Overview/Devices pages also show backend status and errors.
- Confirm `OpenRGB.exe` exists at the full path. Rerun `lumen.exe install --openrgb-path "<full path to OpenRGB.exe>"`, or select the correct `OpenRGB.exe` in the native window.
- With `manage_server = true` and an empty `executable`, Lumen searches PATH, its own directory, `OpenRGB/` and common install locations; a wrong configured path does not fall back. To run OpenRGB fully manually, set `manage_server = false` and run it as an SDK server yourself.
- Remote OpenRGB: `manage_server = true` does not apply; Lumen logs “local OpenRGB only”. Run the remote service manually or set `host` to local.

### A Device Is Missing / Only Some Devices Are Controlled / Want a GPU, RAM, or Keyboard

- First confirm OpenRGB itself sees the device and its SDK server listens on `backend.host:backend.port` (default `127.0.0.1:6742`).
- Run `lumen.exe devices` to see discovered devices, final Controlled/Not selected state, and the **Scheme** column (Inherit / Custom `#XXXXXX N%` / Keep off / `-`). This debug command talks to the backend directly; with supervision and no running Lumen, OpenRGB may not have been launched yet — start `lumen.exe` / `lumen.exe start`, or launch OpenRGB manually first.
- **Only six categories are controlled by default** (Mainboard, Case, Case Fan, Strip, Power Supply, Cooler), so a GPU, RAM, keyboard, mouse, or controller showing “Not selected” is expected. To include a device, turn on its **Takeover** toggle in the Devices page, or add `enabled = true` for it in `[[backend.device_settings]]` (optionally with `mode`/`color`/`brightness`). You can also add categories to `include_kinds` or include devices by name with `include`.
- Check `include_kinds` / `include` / `exclude`: `include_kinds` and `include` are OR-ed, `exclude` outranks both, and a per-device `enabled` overrides all global rules. Confirm the effective config in the Devices page or via `devices[]` in `lumen.exe status --json` (`selected`, `scheme`, `scheme_color`, `scheme_brightness`). After saving config, wait about 1 second for hot reload or click **Refresh devices**; changing only takeover/schemes never restarts OpenRGB.
- If OpenRGB sees devices but Lumen reports “no RGB devices found”, a permission error, or “no devices controlled”: check OpenRGB detection/drivers and privileges, and make sure at least one device is controlled (`lumen devices` prints a hint to check `include_kinds` / `include` / `exclude` / `device_settings`). Run Lumen as administrator or upgrade to the highest-privilege task if needed.

### A Per-Device Scheme Does Not Apply / Device Stays Dark / Keep Off vs. Cancel Takeover

- Schemes apply only to **controlled** devices. In the Devices page turn on **Takeover** for that device, then choose Inherit / Custom / Keep off. For Custom, choose a color and brightness and click **Apply scheme** (or save config and wait for hot reload).
- **Keep off** is a scheme while still controlled: when the global light is on, the device is written black; on global/manual off it is also black. It does not stop controlling the device or affect other devices or schedules. If you simply do not want Lumen to touch a device, turn **Takeover** off: Lumen stops writing it, but its lights keep their previous state and are not automatically turned off.
- **Custom** uses only that device's `color`/`brightness`, independent of global color/brightness. Changing global color/brightness does not overwrite its saved scheme. If custom color does not appear, first check `lumen devices`: the device must be Controlled and its scheme must be Custom `#XXXXXX N%`; also check whether global lights or manual override are off, and whether the backend reports an error.
- `[[backend.device_settings]]` accepts only `inherit`/`custom`/`off` for `mode`. `key` must match the device name or `vendor name` (exact matches first, then wildcards), and `color`/`brightness` must be valid. A validation failure keeps the previous config; see `daemon.log`.

### Device Has No Direct Mode / Some Devices Cannot Be Controlled

- Errors/logs look like: device “XXX” has no Direct or per-LED mode and cannot be controlled in software.
- Do any of: turn off its **Takeover** toggle in Devices; set `enabled = false` for it in `[[backend.device_settings]]`; or add it to `backend.exclude` (wildcard against device name or `vendor name`, e.g. `exclude = ["*XXX*"]`). Save and wait about 1 second for hot reload, or click **Refresh devices**. **Choosing Keep off does not exclude it**: it is still controlled and needs a Direct/per-LED mode to write black.
- Lumen validates all controlled devices before writing: if any lacks a directly controllable mode, no frame is written. Remove or disable the uncontrollable devices so the others can be controlled. Whether a device offers a per-LED mode depends on the OpenRGB driver/hardware mode; Lumen cannot invent one.

### Port 47821 Is in Use / Changing the Port

- Startup failure logs contain “cannot listen on 127.0.0.1:<port> ... port may be in use”. This port is the local internal API used by the GUI background thread and CLI and binds `127.0.0.1` only.
- Recommended: run `lumen.exe stop`; edit `[server] port = <new port>` in `config.toml`; start again with `lumen.exe` (or `lumen.exe start`). Alternatively run `lumen.exe restart` after editing.
- If Lumen is running and you **hot-edit** `server.port`: the old listener does not move; Lumen logs “local API port changed to …, restart required” and records the actual bound port in `status.port` and `state.json.http_port`. `lumen open` / `stop` / `restart` / `status` and online schedule commands use `resolve_running_port` to find the old process. **Restart to make the new port effective.**
- Before starting on a new port, `open` / `start` / `restart` stop the old-port instance recorded in `state.json`, so two instances never control lighting at once.

### Permissions / Autostart

- The ordinary HKCU Run fallback needs no administrator rights, but OpenRGB may not see USB RGB devices. The `lumen install` output and `autostart.detail` in `lumen status --json` show whether the mechanism is a scheduled task (Highest/Normal) or HKCU Run.
- Rerun `lumen.exe install` in an **administrator terminal** (same user) to upgrade to the highest-privilege task; the old HKCU Run value is removed automatically. `lumen uninstall` cleans up both.
- If `lumen install` reports “failed to create autostart”, inspect the `schtasks`/Registry error and retry as administrator. If removing the task fails during `lumen uninstall`, it also asks you to run as administrator.
- After moving `lumen.exe` or the config, rerun `lumen install` so autostart points to the new paths.

### Backend Failures, Retries, and Sync

- After a backend write failure (`backend.ok = false`), the scheduler retries **every 2 seconds** until it succeeds; recovery logs “connection to backend restored, lighting state synchronized”.
- While the backend is healthy, Lumen performs an idempotent full-frame resync **every 60 seconds** (rediscover devices and rewrite the current target) to handle external lighting changes or an OpenRGB restart.
- Supervised OpenRGB launch failures/abnormal exits back off `5s → 10s → 20s → 40s → 60s`; logs report “retrying in N seconds (M consecutive failures)”.
- If a manual on/off command was accepted by the background but not yet applied to the backend, the CLI exits non-zero and reports the actual state; the command remains queued and is retried. Use `lumen.exe status` to inspect `in_sync`, `backend.ok`, and `backend.error`.
- The PID of a Lumen-started OpenRGB appears as `backend.managed_pid` in `lumen.exe status --json` (human `status` also prints “managed OpenRGB process PID …” when connected and supervised). Only an OpenRGB started by this process gets a PID there; a manually started or previously leftover OpenRGB can be used but shows `null`. `backend.managed` only means supervision is enabled in config.

### Logs, State Files, and Reset

| File | Default Windows path | Notes |
| --- | --- | --- |
| Config | `%APPDATA%\Lumen\config.toml` | Change with `--config` / `LUMEN_HOME`; saving from CLI/GUI rewrites it and drops comments. |
| Log | `%APPDATA%\Lumen\daemon.log` | Append-only; while running, rolls to `daemon.log.1` when it exceeds 2 MiB (also checked at startup). The GUI Logs page/status API show only recent entries. |
| State | `%APPDATA%\Lumen\state.json` | Last event key, `last_tick_at`, manual override, last successful power state, actual HTTP port, update time; if corrupt, backed up as `state.json.corrupt` and reset to defaults. Do not use it instead of `lumen uninstall`. |

- Inspect status with `lumen.exe status` / `status --json`; the GUI Logs page shows recent logs newest first.
- To reset, run `lumen.exe uninstall`, make sure no old process remains, then back up and remove the config directory as needed and reinstall. A normal uninstall never deletes these files.
- Incorrect system time/timezone makes schedules fire at the wrong time; fix Windows time/timezone first.

## Development and Testing

The project uses Cargo (Rust 2024 edition). Main dependencies: `tokio`, `axum`, `clap`, `serde`/`serde_json`/`toml`, `chrono`, `anyhow`/`thiserror`. Native UI dependencies: `eframe 0.31.1` (`egui`; Windows uses `wgpu` (DX12) with `default_fonts`, because the `Cargo.toml` comment records that `glow`/OpenGL produced only a blank window on the test machine; non-Windows uses eframe's default features), `tray-icon 0.21.0`, and `rfd 0.15.4`.

```powershell
cd <your-clone-directory>
cargo test
cargo build --release
```

Source modules:

- `src/main.rs`: CLI entry, no-subcommand default GUI, install/uninstall/process management, status printing, offline schedule editing.
- `src/gui.rs`: eframe/egui native window and custom WinUI-style widgets (including Devices page per-device takeover/schemes), system tray worker, rfd file dialog, background tasks, Windows enter-tray/restore/working-set trimming.
- `src/guictl.rs`: `GuiSignals` (one-shot `show`, sticky `quit`).
- `src/schedule.rs`: pure schedule engine.
- `src/core.rs`: shared state machine (true-arrival `last_tick_at`, manual override, rule editing, hot reload, per-device takeover/schemes, light backend rebuild vs. full switch, retries, status/logs).
- `src/config.rs`: config model/validation (including `include_kinds` and `device_settings`), paths, atomic writes, wildcards, `effective_device` resolution.
- `src/backend/`: `openrgb.rs` (minimal OpenRGB SDK protocol v5 client: negotiates `min(server, 5)`, reads controllers/modes, switches modes, writes per-device LED colors), `openrgb_service.rs` (supervision and exponential backoff), `mock.rs` (demo backend: 24-LED mainboard + 48-LED fan controlled by default, optional 10-LED RAM stick), `mod.rs` (trait, types, category mapping, `apply_device_settings`, `device_led_color`).
- `src/server.rs`: loopback-only local API, Host/Origin/Sec-Fetch-Site guard, `spawn_gui_backend`, scheduler loop.
- `src/client.rs`: minimal local HTTP client for the CLI.
- `src/service.rs`: Windows scheduled task / HKCU Run value / Linux systemd user service.
- `src/winutil.rs`: Windows std-handle inheritance handling and hiding the console window when running exclusively in it.

Test coverage and boundaries:

- **Unit tests (62 currently)**: schedule engine; config (default chassis-only categories, `include`/`include_kinds`/`exclude` and per-device `enabled` override, `device_settings` validation and TOML round-trip); core state machine (true arrival and rule edits not clearing manual override, per-device takeover/custom/keep-off persistence and light backend rebuild without restarting OpenRGB, empty-file ignore, two-equal-hash hot reload, and more); OpenRGB wire protocol; OpenRGB supervisor backoff; Mock backend (2 of 3 devices, 72 LEDs default, RAM custom scheme); local API request guard; autostart command line/status; HTTP client parsing; `GuiSignals`; Windows handle inheritance; etc.
- **OpenRGB wire protocol**: tested automatically with a built-in **Fake OpenRGB server** (a test double listening on a real TCP socket) for frame format, protocol negotiation, controller/mode parsing, Direct selection, brightness handling, per-LED writes, black on off, errors when no Direct mode without partial writes, include/exclude selection, and unreachable-server errors.
- **Integration tests (7 currently, `tests/e2e.rs`)**: Mock backend only, isolated temp directories under `target/test-tmp`, and random ports. The first six run a **headless `lumen daemon`** and cover health/status, on/off/auto/brightness/color with persistence, CLI schedule CRUD online/offline, config hot reload (valid, invalid, empty file, recovery), HTTP endpoints/validation (including `/api/gui/show` returning `409` in headless mode), and `stop` releasing the port. The seventh drives `spawn_gui_backend + GuiSignals + Mock Core` via the library API **without creating a window/tray**, validating the one-shot GUI-mode `/api/gui/show` signal, Host/Origin/Sec-Fetch-Site guard (including CLI and same-origin requests), and clean `/api/shutdown` exit without a GUI loop. **They never call `install`/`uninstall`, never open a native window, and never touch real hardware.**
- **Release build**: `cargo build --release` (Windows x64, wgpu/DX12) produces 12,308,480 bytes, SHA-256 `9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`. All 62 unit tests and 7 e2e tests passed before this release build; the final code is re-run once more before publication.

### Verification Boundaries (Honest Scope)

- The OpenRGB wire protocol is covered by the Fake OpenRGB server and by real OpenRGB supervision/writes in the current deployment; **other OpenRGB versions and other motherboards/cases or RGB hardware are not verified**.
- **Verified in the current real deployment:** OpenRGB 1.1 portable at `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe` runs stably under Lumen as `OpenRGB.exe --server` (no `--no-gui`). OpenRGB detected a mainboard, a discrete GPU, a keyboard, and a gamepad controller (specific models are not disclosed). With the default six-category policy Lumen controlled only the mainboard (1 of 4). During verification the GPU was enabled through the Devices page; `[[backend.device_settings]]` persisted and survived a restart. Selected mainboard + GPU both use `scheme=inherit`, 5 LEDs total, global `#4FC3F7` at 80%, `in_sync=true`; keyboard and controller remain uncontrolled. `lumen off` / `lumen auto` verified the real write path. A separate isolated daemon instance applied a custom `#FF8800 · 60%` scheme to the real mainboard (`scheme=custom, scheme_color=#FF8800, scheme_brightness=60, in_sync=true`); the test instance was then stopped and the main instance restored global `#4FC3F7` at 80%. **Not yet exercised:** writes to the keyboard/controller, a custom scheme on the real GPU, and other hardware/OpenRGB versions.
- **Windows Scheduled Task / Linux systemd:** automated tests never call `install`/`uninstall`. On this machine, `install` registered `Lumen Lighting Daemon` with `State=Ready`, `RunLevel=Highest`, action `lumen.exe --config ... gui --minimized`, and removed the old HKCU Run value; **a logoff/logon autostart run has not been tested**. The HKCU Run fallback was smoke-tested on a `%LOCALAPPDATA%` copy. The Linux systemd user service is unverified.
- **Native GUI / tray verified facts:** the window starts, and `docs/screenshot-native.png` is updated to a real OpenRGB backend screenshot (dark theme, OpenRGB SDK connected, real devices, only mainboard 1 of 2 controlled); layout, Chinese fonts, and the four views render correctly. **New tray behavior:** `CloseMainWindow` (`WM_CLOSE`) leaves the process alive and `Responding=true`, minimizes the window with `WS_EX_TOOLWINDOW`, removes Lumen from the taskbar, keeps CPU idle, and leaves WS around 2 MB; `lumen open` restores `WS_EX_APPWINDOW` with `SW_RESTORE` and foreground, bringing back the taskbar icon/title with `Responding=true`. **`--minimized` startup** was verified as iconic/tool-window (extended style `0x190`), CPU about 0.02 s per 4 s, API healthy, and recoverable via `lumen open`. `/api/gui/show`, repeated tray→show cycles, and `/api/shutdown` from the tray state exiting cleanly and releasing the port were verified; CLI color/brightness, power, Restore Auto, and add-schedule commands during a GUI run all hit the same Core and appear in logs.
- **Devices page boundary:** device cards, Takeover toggle, three scheme segments, custom color/brightness editor, and Apply/Cancel layout were rendered in an isolated Mock test instance (`docs/screenshot-devices.png` is an illustration with demo/test data). Under real OpenRGB, the Core/config/apply path for per-device takeover and schemes is covered by the 62 unit tests, the real mainboard custom-scheme test above, and the real discrete GPU takeover enabled through the GUI and persisted across restart (5 LEDs with the mainboard under the global color, `in_sync=true`). **Our automated CUA authorization timed out and did not click every new Devices control** (Toggle, swatches, input, slider, Apply scheme); tray menu/icon clicks and the rfd file dialog were likewise not individually mouse-tested, while the close-to-tray flow was tested via `CloseMainWindow`/`WM_CLOSE`. The GUI has no automated pixel/screenshot regression tests and integration tests create no windows.
- **Performance** figures are from the environment in [Performance and Resource Usage](#performance-and-resource-usage); different GPUs/drivers/Windows versions can differ. Working Set is not private commit.
- **Development-environment note:** under restrictive policies, unsigned native programs built under a restricted source directory may be denied `%APPDATA%`/registry writes; running a copy from `%LOCALAPPDATA%\Programs\Lumen` works and is also why tests use `target/test-tmp`.

## Known Limitations and License

- Each controlled device supports only a **single static color** (inherit global, its own custom color/brightness, or keep-off while globally on), plus software brightness and global scheduled/manual on/off. Hardware effects, music sync, multi-zone gradients, per-LED patterns, and multiple colors inside one device are **not supported**.
- “Off” writes black; it does not cut motherboard 5V ARGB power or PSU power. Standby power, firmware behavior, and vendor-software takeover are outside Lumen's control.
- Uses system local time with no dedicated timezone/DST handling; a wrong system clock directly affects schedules.
- No OS sleep/wake notification integration; the scheduler polls every 300 ms, does not run while asleep, and catches up once to the most recent trigger after wake/startup.
- Only OpenRGB and Mock backends are built in. Lumen does not directly touch USB/SMBus/EC or vendor SDKs. OpenRGB must support the device, and the device needs a Direct or per-LED-flag mode; otherwise exclude or disable it.
- `manage_server` works only for local OpenRGB. Remote SDK servers must be kept running manually. Lumen does not install OpenRGB or its drivers.
- Exiting/uninstalling Lumen does not terminate supervised OpenRGB, which may keep running; terminate it manually if desired. Backend switches/hot reload of connection fields terminate only the OpenRGB child that the current supervisor owns.
- The native window/tray path is Windows-first. On Linux/macOS, tray and show behavior partly relies on egui viewport commands, and the Win32 enter-tray/restore/working-set helpers are no-ops; they were not validated equivalently to Windows, and the performance optimizations were not measured there. Missing CJK fonts can render Chinese as boxes.
- The UI does not support editing an existing schedule rule in place (only add, enable/disable, delete) and offers no settings page for startup beyond the system tray; manual light/dark theme selection lasts only for the current run.
- Version `0.1.0`, **MIT License** (see [LICENSE](LICENSE)). Verified scope is limited to the deployment described above; other boards/devices, per-device schemes on real non-mainboard hardware, every mouse interaction on the new Devices page, a logoff/logon autostart trigger, and Linux systemd remain unverified. Confirm schedules and device schemes in demo mode first, then validate on your target machine.

