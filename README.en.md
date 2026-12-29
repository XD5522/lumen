# Lumen — Case Lighting Manager (Native Desktop)

[简体中文](README.md) | English

Lumen is a small **Rust** desktop utility for controlling PC case and motherboard lighting through the **OpenRGB SDK**. Its main purpose is reliable **scheduled lighting on/off**, something motherboard vendor software often lacks, plus manual power, color, and brightness control. By default, Lumen only takes over chassis/motherboard-class lighting; other devices such as GPUs, RAM, keyboards, and controllers remain visible and can be enabled individually, with an independent static color, brightness, or a keep-off scheme. Schedule rules can be scoped to specific devices (for example, turning off only one fan), and existing rules can be edited in the GUI.

One `lumen.exe` contains the **native desktop window, system tray, scheduler and state machine, local API, OpenRGB supervisor, and autostart setup**. Run it directly and a native WinUI 3 / Fluent-style window opens. Clicking the upper-right X **tucks Lumen into the system tray notification area** (on Windows 11, by default in the hidden-icon overflow panel behind the taskbar's `^`) and keeps it working in the background: the window is minimized and then hidden (`SW_MINIMIZE` → `SW_HIDE`), so no taskbar button and no Alt+Tab entry remain and no small title-bar ghost is left at the desktop's lower-left corner. The title-bar “—” button is an ordinary minimize to the taskbar (taskbar button and Alt+Tab kept). Logon autostart `gui --minimized` likewise resides only in the tray. No browser, command line, or `.bat`/`.ps1` scripts are required for normal use.

> Current version: `0.2.5`, MIT License (see [LICENSE](LICENSE)). See [docs/DESIGN.md](docs/DESIGN.md) for implementation details and [config.example.toml](config.example.toml) for a commented configuration example.

![Native overview — real OpenRGB backend, mainboard only by default](docs/screenshot-native.png)

*Native overview (real OpenRGB backend): OpenRGB SDK connected; by default only the test mainboard is controlled. In this screenshot two devices were enumerated and only one device / one LED is controlled; other devices are not written. Left navigation: Overview / Schedule / Devices / Logs (the screenshot shows the previous four-page navigation; the current version adds a Settings page as the fifth page).*

## Features

- **Native window + system tray**: An `eframe/egui 0.31` WinUI 3 / Fluent-style UI drawn natively, with `tray-icon` for the tray icon/menu and `rfd` for system file dialogs. No browser, no embedded WebView, and no command line needed for daily use.
- **Close button X tucks into the system tray notification area (v0.2.4)**: clicking the upper-right X switches the window to a tool window, minimizes it, and immediately hides it (`SW_MINIMIZE` → `SW_HIDE`). **The taskbar button disappears, Alt+Tab cannot reach it, and the small title-bar ghost at the desktop's lower-left corner is eliminated**; only a tray notification-area icon remains (Windows 11 keeps it in the taskbar's `^` hidden-icon overflow panel by default) while the process keeps running and scheduling lighting. The title-bar **“—” button** is an ordinary minimize to the taskbar (taskbar button kept, Alt+Tab still works). Real exit is only via tray Exit, `lumen stop`, or `/api/shutdown` (or Close when tray creation fails). The first-frame cached HWND (`raw-window-handle` 0.6) fix for unresponsive Close is retained.
- **Chassis/mainboard lighting by default, other devices opt-in**: The default categories are `Mainboard / Case / Case Fan / Strip / Power Supply / Cooler` (localized Chinese kind names in the config). GPUs, RAM, keyboards, mice, and controllers are listed but not written unless enabled in the Devices page or in `[[backend.device_settings]]`.
- **A lighting scheme per device**: Each controlled device can `inherit` the global color/brightness, use its own `custom` color and 1–100 brightness, or stay `off` while the global light is on. Turning the global light off (or a manual off) makes every controlled device black. A per-device scheme never changes the global settings or other devices.
- **Reliable, device-targeted scheduling**: Each rule can carry `targets` (empty = all controlled devices), recurring by local weekday and time. Each controlled device follows the most recent enabled rule applicable to it; with no applicable rule it defaults to on. Missed points after sleep/shutdown are caught up; an off/on conflict in the same minute resolves to off.
- **Editable rules and safe manual override**: The Schedule page can edit an existing rule's name, action, time, weekdays, enabled state, and targets (HTTP `PUT /api/schedules/{index}` is the equivalent). A manual global on/off that does not exactly match the pure automatic plan enters manual override and uniformly covers all controlled devices. Adding, editing, enabling, disabling, or deleting rules never clears override; it ends when any enabled rule's next real scheduled time arrives, or on `lumen auto` / Restore Auto.
- **HSV color wheel**: The Overview global color card and the per-device custom scheme editor add a draggable HSV wheel (hue/saturation) plus a value (V) slider. Picking updates the preview and HEX text live, but only pressing Apply / Apply Scheme writes to Core. The nine presets and HEX input remain; a collapsed wheel is not drawn and costs no idle overhead.
- **Fix for “the whole case flashes every few minutes” (v0.2.1)**: the 60-second periodic task is now a read-only backend health check (read the device list and confirm connectivity only; no mode switch and no LED writes). Hardware is written only on state changes. When OpenRGB is already in the target Direct mode and that mode has no brightness field (the USB ARGB mainboard and both RAM controllers on this machine, Direct `flags=0x20`), Lumen skips the redundant `UpdateMode` and only writes LED colors; a discrete GPU's brightness-capable Direct mode (`flags=0x130`) still receives `UpdateMode` to raise device brightness to maximum. The periodic rewrite/redundant mode switch that caused flashing is fixed and deployed; whether the actual visual flicker is completely gone still awaits real-machine user confirmation.
- **Manage autostart in the Settings page**: the fifth sidebar item **Settings** (gear icon) shows the current autostart mechanism and details and offers Enable autostart / Disable autostart directly. It prefers the highest-privilege logon scheduled task and falls back to HKCU Run. It also shows version, config file, lighting backend, running state (PID and Auto/Manual), and the local API address. Privilege detection reads the task XML `RunLevel`, independent of the system display language.
- **One executable, resident in the background**: Native UI, tray, scheduler, OpenRGB supervision, and the local API all live in one `lumen.exe` (the local API runs on a background thread). No extra runtime or scripts.
- **Single-file download**: The GitHub **Releases** page provides `Lumen-v0.2.5-windows-x64.exe` for Windows x64; save and double-click to run. A source build produces the same single `lumen.exe` with identical functionality.
- **Two Windows autostart paths**: First try a **highest-privilege logon scheduled task** named `Lumen Lighting Daemon`; since v0.2.5 the task is rewritten to have **no execution-time limit** (`ExecutionTimeLimit=PT0S`), **restart on failure** (`RestartOnFailure`: retry after 1 minute, up to 3 times), and battery stop/start blockers disabled. If that fails, fall back to the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Lumen` (written via the Win32 Registry API directly). On Linux, a systemd user service is used.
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
5. **RAM lighting requires OpenRGB to run as administrator and a third-party PawnIO driver.** On Windows, OpenRGB accesses DDR5 RAM lighting (such as ENE controllers) over SMBus/I2C. Lumen's highest-privilege logon scheduled task starts the supervised OpenRGB with highest privileges, so it can access RAM; starting OpenRGB manually from an ordinary terminal may not detect RAM. **PawnIO is not bundled with Lumen:** official source [pawnio.eu](https://pawnio.eu/). This deployment installed `PawnIO_setup.exe` version 2.2.0 from the official site; its code signature is Valid (signer `namazso.eu`), the silent install parameter is `-install -silent`, and it installs to `C:\Program Files\PawnIO` by default. Uninstall with the installer's `-uninstall -silent` or via the system uninstall entry “PawnIO 2.2.0”. Whether your DIMMs are supported depends on OpenRGB and their controller; not every brand/model is guaranteed.
6. **Motherboard ARGB header LED counts come from OpenRGB's zone configuration.** If OpenRGB reports an `Addressable RGB Header` zone as 0 LEDs, Lumen never writes to that zone (so case fans/strips may not light or may not turn off). Resize the zone to the real LED count in OpenRGB (this deployment set each of three headers to 100, giving the mainboard 301 LEDs), then let Lumen resync. Lumen does not currently guess the LED count of each ARGB header; see the [ARGB troubleshooting](#case-argb-fansstrips-do-not-light-or-turn-off-zone-reports-0-leds).

### Important Boundaries

- **Turning lights off is a software blackout.** Lumen writes RGB `[0, 0, 0]` to every LED of each controlled device. It does **not** cut the motherboard 5V ARGB rail, PSU power, or any physical power. Devices may remain powered in standby.
- **Lumen cannot guarantee control when:** OpenRGB does not detect a device; the device has no `Direct` or per-LED-color mode; or the BIOS, vendor lighting software, another RGB tool, or firmware takes the controller back. Lumen may report an error, leave the lights unchanged, or be overridden by the other program.
- **Each device is a single static color; no per-LED, zone, or dynamic effects.** All LEDs on one controlled device share one color (global, its own custom color/brightness, or black for keep-off). Applying a frame switches controlled devices to `Direct` or another per-LED-capable mode. Hardware effects, music sync, multi-zone gradients, per-LED patterns, and multiple colors inside one device are not supported.
- **Verified on a real deployment (baseline measured on v0.2.0 and re-verified on v0.2.1; not a guarantee for every machine):** The test machine has two RGB DDR5 memory modules. OpenRGB 1.1 portable (`%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`) runs under Lumen's supervision as `OpenRGB.exe --server` with administrator rights. After installing PawnIO 2.2.0 and restarting OpenRGB, Lumen enumerates **6 devices**: a mainboard, a discrete GPU, two `ENE DRAM` DIMMs (8 LEDs each), a keyboard, and a gamepad controller. The default six-category policy still controls only the mainboard; the GPU was enabled in the Devices page and persisted across a restart, and `[[backend.device_settings]]` entries with `key = "ENE DRAM"`, `enabled = true`, `mode = "inherit"` enabled both same-named DIMMs. **Actual v0.2.1 deployment:** `version=0.2.1`, `on=true`, `mode=auto`, `in_sync=true`; about 12 seconds after startup it had discovered and selected **4 of 4 devices** (mainboard + discrete GPU + two ENE DRAM), **321 LEDs** total (301 mainboard + 4 GPU + 16 RAM), all `scheme=inherit`, current global color `#B2E6F7`, brightness **100%** as set by the user. The keyboard and gamepad controller were hot-plugged later and remain uncontrolled (6 devices enumerated in total, 4 selected). Earlier verification confirmed the real write path with `lumen off` / `lumen auto`; OpenRGB originally reported the mainboard's three `Addressable RGB Header` zones as 0 LEDs, and after OpenRGB `ResizeZone` set each to 100 the mainboard reported 301 LEDs (1+100+100+100); `lumen off` wrote all of them black and the real GUI user confirmed the case lighting turns off normally, with 100/100/100 surviving an OpenRGB restart. An isolated headless test instance applied a custom scheme `#FF8800` at 60% to the real mainboard (`in_sync=true`), then the main instance restored the global color; the current formal instance is `#B2E6F7` at 100%. Local API checks on a formal instance (measured on v0.2.0) verified `POST` adding a rule targeted at `ENE DRAM` (correct `targets`/`targets_label`), `PUT` editing an existing rule (name/time/weekdays/enabled/multiple targets), and `DELETE` removing the test rule, restoring the original two rules with `in_sync=true` (no leftover test rule). The palette, schedule editing, multi-select, and Settings page layouts were verified by native-ui in an isolated Mock instance. **Flicker fix:** the periodic rewrite was replaced by a read-only health check and redundant `UpdateMode` is skipped when already in a brightness-less Direct mode; it is fixed and deployed in v0.2.1, but whether the actual visual flicker is completely gone still awaits real-machine user confirmation. **Not yet verified:** other RAM brands/models, keyboard/controller takeover writes, a custom scheme on the real GPU, real mouse clicks on the Settings page Enable/Disable autostart buttons, other hardware/OpenRGB versions, every new control clicked individually by our own automation, a logoff/logon autostart trigger, and Linux systemd. See [Development and Testing](#development-and-testing).

## Download and Quick Start

### 1. Download from GitHub Releases (recommended for most users)

Download **`Lumen-v0.2.5-windows-x64.exe`** from [GitHub Releases v0.2.5](https://github.com/XD5522/lumen/releases/tag/v0.2.5) (direct link: [Lumen-v0.2.5-windows-x64.exe](https://github.com/XD5522/lumen/releases/download/v0.2.5/Lumen-v0.2.5-windows-x64.exe); source: [XD5522/lumen](https://github.com/XD5522/lumen)):

- **Single file, no installer, double-click to run.** On first run without a config, Lumen creates a Mock demo config and opens the native window; it does not touch real lighting.
- **For real lighting, install OpenRGB separately**, then either select `OpenRGB.exe` in the Devices page or run `install --openrgb-path` from an administrator terminal to add logon autostart.
- The `v0.2.5` Windows x64 release is **12,498,944 bytes** with SHA-256 `e5934bb1bcf7801e7ff477fe7029d1cfe9927027a16cefd5ba2a469ee59a4039`. The repository's [dist/lumen.exe](dist/lumen.exe) has the same hash as this release build; the Release asset name includes version and platform.
- **Download vs. source build:** the Release asset is exactly the single `lumen.exe` produced by `cargo build --release`, with identical functionality. The download does not need a Rust toolchain.
- The Release asset and `SHA256SUMS.txt` are published together at [v0.2.5 Release](https://github.com/XD5522/lumen/releases/tag/v0.2.5).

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
- Installs logon autostart. From an administrator terminal Lumen first creates the **highest-privilege scheduled task** `Lumen Lighting Daemon`; since v0.2.5, after creation it exports the task XML, removes the default 72-hour run limit, adds a 1-minute × 3 restart-on-failure policy, and re-registers the task (keeping highest privileges, logon trigger, and the original exe/config command line). If task creation or XML patching fails it falls back to the **current-user HKCU Run value** (no admin needed, but OpenRGB may not be able to access USB lighting; the output says to rerun `install` as administrator). A successful task registration removes any old HKCU Run value to avoid double startup.
- Immediately starts Lumen minimized in the tray as `lumen.exe --config <config> gui --minimized`. No browser opens; Lumen starts and supervises OpenRGB in the background.
- No `.bat` / `.ps1` scripts are installed. Uninstalling does not remove OpenRGB.

From an ordinary terminal the same command usually cannot create a highest-privilege task; Lumen falls back to `HKCU\...\Run` and prints: if OpenRGB cannot detect USB lighting, rerun `lumen install` as administrator to upgrade the task.

**Prerequisites for RAM lighting and case ARGB:**

- **RAM (for example ENE DRAM):** install PawnIO first and let OpenRGB run with administrator rights (the highest-privilege scheduled task or an elevated launch does this). OpenRGB started from an ordinary terminal may not see RAM lighting. After OpenRGB detects the DIMMs, enable takeover in Lumen's Devices page or by name (`RAM` is not one of the default six categories). See [Important Boundaries](#important-boundaries) and [RAM troubleshooting](#ram-lighting-does-not-appear--ene-dram-not-detected).
- **Case ARGB fans/strips:** check that the corresponding `Addressable RGB Header` zone in OpenRGB does not report 0 LEDs. If it does, use Resize Zones in OpenRGB to set the real length (100 per header in this deployment), then let Lumen resync. Lumen does not auto-detect strip lengths; see [ARGB troubleshooting](#case-argb-fansstrips-do-not-light-or-turn-off-zone-reports-0-leds).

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
- **Close the window:** clicking the upper-right X **tucks Lumen into the system tray notification area** (v0.2.4): the window becomes a tool window and is minimized then hidden (`SW_MINIMIZE` → `SW_HIDE`); the taskbar button disappears, Alt+Tab cannot reach it, and no small title-bar ghost remains at the desktop's lower-left corner. Only a tray notification-area icon remains in the hidden-icon panel (by default behind the taskbar's `^` on Windows 11) while the process keeps running in the background, scheduling and dimming lights. Tray left-click/double-click, Show Lumen in the tray menu, or `lumen.exe open` restores the window, taskbar button, and Alt+Tab entry. The title-bar **“—” minimize button** remains an ordinary minimize to the taskbar (taskbar button and Alt+Tab kept) and differs from the X close button. To really quit, choose Exit in the tray or run `lumen.exe stop` / `lumen.exe uninstall`.
- **Status:** `lumen.exe status` (or `--json`).
- **Quit and remove autostart:** `lumen.exe uninstall` keeps config, state, and logs, and does not remove OpenRGB or the exe.
- Tray right-click menu: Show Lumen, separator, Turn On, Turn Off, Restore Auto, separator, Exit. Left-click or double-click the tray icon also shows the window.

## Native Desktop Window and System Tray

Lumen's main UI is a native Windows desktop utility window (see the overview screenshot at the top, “Native overview — real OpenRGB backend, mainboard only by default”, and the isolated-instance Devices screenshot below). Its default title is `Lumen · 机箱灯光管家` and its initial size is about 1080×720 (minimum 900×600). The interface is drawn with egui in a WinUI 3 / Fluent style: rounded cards, pill ToggleSwitches, sliders, segmented buttons, badges, and InfoBars. It uses system fonts (Segoe UI and Microsoft YaHei first on Windows), requires no extra runtime, and does not use an embedded browser or WebView.

**Layout and Theme**

- The left side is a custom `NavigationView`-style sidebar (208 px normally, a 64 px icon rail on narrow screens): Lumen logo and name at the top, five pages (Overview / Schedule / Devices / Logs / Settings, with a gear icon for Settings), and at the bottom daemon/sync badges, version, and local API port `127.0.0.1:<port>`.
- The header shows the page title and subtitle, a backend status chip (Demo mode / `<backend>` connected / Backend not connected; click it to open Devices), and a light/dark theme button.
- The theme follows the system at startup. The button toggles light/dark manually; after a manual toggle Lumen stops following the system for the rest of the run (the choice is not persisted).
- InfoBars may appear for errors (dismissible), a running background task, or a success notice that disappears after about 6 seconds.

**The Four Pages**

1. **Overview** (default)
   - **Actual lighting status** card: a painted light preview (color/brightness aware; grey when off), heading “Lights on / Lights off”, current brightness and color, mode badge (Auto / Manual override), and sync badge (In sync / Syncing… / Backend disconnected). Below is the **Turn lights on** ToggleSwitch (manual power, reflects `desired_on`); in manual override a **Restore Auto** button appears. A hint at the right explains whether automatic or manual control is active.
   - **Brightness** and **Color** cards: these are the **global** brightness and **global** color and apply only to controlled devices whose scheme is Inherit; they never overwrite custom devices. Brightness is a 1–100 slider committed when released/clicked; while lights are off it says changes take effect at the next on. Nine preset swatches (Blue, Cyan, Green, Amber, Orange, Red, Magenta, Purple, Warm White) apply immediately. The Custom field accepts `#RRGGBB` and applies via the button or Enter; invalid input shows an inline error. Next to the Color heading is a **Palette / Hide palette** button: expanding it shows a custom-painted HSV wheel (angle = hue, radius = saturation), a Value `V` slider (0–100%), a current-color preview chip, and live HEX/HSV readings. Clicking or dragging the wheel or V slider only updates the HEX input and preview; it does **not** write Core until you press **Apply** or Enter. Choosing Hide palette stops drawing the panel, so it adds no idle drawing cost.
   - **Next schedule**: next trigger time, on/off badge, rule name, localized date, countdown, and “Applies to: <targets_label>”. With no enabled rules it shows “Default on” and an “Add rule” shortcut.
   - **Rule preview**: the first four rules (time, action dot, name, Next / Disabled tags; hover shows rule name, days, action, and scope). Click a row or “View all” to open Schedule.
   - **Runtime environment**: backend label and demo/real, endpoint, controlled/total devices and LED count, uptime, local API address.
2. **Schedule**
   - **Rules** card: time, name, on/off badge, repeated weekdays, a Next or Editing tag (the next rule and the rule being edited are highlighted), and a third line with **Applies** + `targets_label` (truncated if long; hover reveals the full scope). Each row has an enable/disable ToggleSwitch, a pencil **Edit rule** button, and a delete button. You can add, edit, enable/disable, and delete rules; reordering is still not supported.
   - **Add/Edit rule** card: in add mode the title is “Add rule”, the switch reads “Enable after adding”, and the primary button is “Add rule”. Clicking Edit fills the rule's `name/action/at/days/enabled/targets`, changes the title to “Edit rule”, shows “Editing <name>” and the hint “Changes take effect immediately after Save changes; editing a rule does not reset the current manual override.”, changes the primary button to **Save changes**, and shows **Cancel edit**.
   - Form fields: name (up to 40 characters), action segment (Turn On / Turn Off), 24-hour `HH:MM` time field, seven weekday chips (Mon–Sun) with Every day / Weekdays / Weekend presets, and the **Applies to** picker.
   - **Applies to picker:** the hint says “All devices applies to every controlled light (including devices taken over later); you can also choose only one or several devices.” The scrollable option list starts with “All devices · all controlled lights”; below it, devices are deduplicated by name (case-insensitively) and shown as `name · kind`, with “(not controlled)” on devices outside takeover. `toggle_schedule_target` works as follows: while `targets` is empty (All devices), clicking a device selects only that device; with a non-empty selection, clicking adds or removes that device; removing the last one clears `targets` and returns to All devices. Selecting “All devices” clears the selection. Saved targets that are not in the current snapshot (offline devices, hand/CLI-written wildcards, or old names) are preserved and shown as a warning row “Specified: … (not currently found; click to remove)”; they are written back unchanged and are not resolved or dropped by the form. A summary below shows “Current selection: All devices” or “Current selection: N devices (<targets_label>)”.
   - Submit: trims the name, validates `HH:MM` and at least one weekday, trims `targets`, deduplicates them case-insensitively, and rejects more than 64; it then builds `ScheduleDraft`. Add calls `add_schedule_at`; Edit calls `update_schedule_at(index, draft, now)` (duplicate-name check excludes itself). Success exits edit mode, clears the form, and shows “Added/Saved schedule … · Applies to: …”; failure keeps the input and shows an inline error. If list indices shift while editing, `reconcile_schedule_edit` finds the rule again by name; if the rule was deleted, editing exits with a notice.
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
       - Clicking **Custom** only changes a local draft (`selected_mode`); it does not write Core yet. The custom editor shows nine preset swatches, a `#RRGGBB` input with a color preview chip, a **Palette / Hide palette** button (expanded, `color_wheel_panel` draws an HSV wheel + value V slider + preview/HEX/HSV readout using the draft's local `WheelState`; dragging only updates the draft and marks it dirty), an **Apply scheme** primary button (plus **Cancel** when the currently effective scheme is not Custom), a 1–100 brightness slider labelled “applies only to this device”, and an error InfoBar. Until applied, a warning says “Custom scheme not applied yet: choose a color and brightness, then click Apply scheme to switch this device to Custom.” Apply validates `#RRGGBB` and starts `set_device_scheme_at(name, Custom, Some(hex), Some(brightness), now)` in the background; success reports “Applied custom scheme: #XXXXXX · N%”.
     - **Draft synchronization:** a `DeviceDraft` per device stores `selected_mode`, color text, brightness, `dirty`, the last Core seed, an error, the palette open flag `wheel_open`, and its local `WheelState` (HSV plus last hex). `sync_device_drafts` keeps drafts only for currently controlled devices; clean drafts follow the latest Core state, while drafts being edited or awaiting Apply are not overwritten by the ~220 ms status polling. Removing takeover drops that device's draft. Dragging the wheel or V slider updates `color_input`, HSV, and the preview and sets `dirty=true`, but writes no Core state. On success `poll_task` drops the pending device's draft and rebuilds from Core (the expanded palette state is preserved when the editor is rebuilt); on failure the draft, palette state, and error are kept for correction and retry.
     - **Background execution:** the Takeover Toggle (`set_device_enabled_at`), scheme switches, and Apply scheme all run on a background `lumen-gui-task` thread via `spawn_task`; `busy` is set, all device-card controls are disabled, and a progress InfoBar is shown. In Core these operations only rebuild the backend object and immediately re-apply lighting; the supervised OpenRGB process keeps running.
   - An empty device list shows “No devices found” with a demo/real-backend hint.
4. **Logs**: the “Recent logs” card shows up to 80 entries (`time` + `message`, newest first) in a scrollable view.
5. **Settings** (gear icon; autostart and runtime environment)
   - The fifth sidebar item, with subtitle “开机自启、运行环境与版本信息” (Autostart, runtime environment, and version). Autostart status is read once when entering Settings and cached; it is not queried on every frame or status poll. It is read again only when you click **Reload status** at the upper right or after an install/uninstall task finishes (success or failure).
   - **Autostart** card: a status badge beside the title shows Enabled / Disabled / Reading…, and a **Reload status** link at the upper right is disabled while busy. The explanation reads: “登录 Windows 后自动启动 Lumen 到系统托盘（不弹出窗口），让定时开关灯与后端守护持续生效。优先使用最高权限的登录计划任务，失败时回退到当前用户的启动项；更高权限可保证 OpenRGB 稳定访问主板、内存等灯光设备。” Two rows, **Current mechanism** and **Details**, show the actual state (for example `Windows 计划任务（登录时触发）` / `已安装，使用最高权限运行`). Before the first read it shows “正在读取开机自启状态…”.
   - When installed, a standard **Disable autostart** button appears with the hint “关闭后，下次登录 Windows 时 Lumen 不会自动启动到托盘；当前正在运行的 Lumen 不受影响。” When not installed, a primary **Enable autostart** button with a check icon appears with the hint “启用后会注册登录启动任务；若系统拒绝最高权限计划任务，会自动回退为当前用户启动项。”
   - Clicking disables the button and shows the InfoBar “正在更新开机自启设置，请稍候…”. A background thread calls `lumen::service::install_autostart` / `uninstall_autostart` with the currently running exe and the config path from the snapshot. Success puts the service's returned message in the top success notice; failure puts the error in the top error InfoBar. After the task finishes (success or failure), the real status is read again.
   - **Runtime environment** card: Version (`Lumen v{version}`), Config file, Lighting backend (`<backend> · Connected / Demo mode (no real hardware) / Not connected`), Running state (`Running (PID N) · Auto / Manual override`, or “Daemon not running”), and Local API (`127.0.0.1:<port>`).

**System Tray**

- Right-click menu: **Show Lumen**, separator, **Turn On**, **Turn Off**, **Restore Auto**, separator, **Exit**. Left-click or double-click the tray icon also shows the window. Tooltip: `Lumen · 机箱灯光管家`.
- **Closing the window (X)** in v0.2.4 **tucks Lumen into the system tray notification area**: on `CloseRequested`, the UI sends `ViewportCommand::CancelClose` and sets `hide_request` (non-Windows falls back to `Visible(false)`); the tray worker's `enter_tray` switches the window to `WS_EX_TOOLWINDOW` (clearing `WS_EX_APPWINDOW`), calls `ShowWindow(SW_MINIMIZE=6)` so `wgpu` receives the 0×0 Resize/stops rendering, and **immediately calls `ShowWindow(SW_HIDE=0)`** to hide the window. This removes the 237×39 small title-bar ghost that a minimized tool window leaves at the desktop's lower-left corner, without returning to the early direct `Visible(false)` 100% CPU spin. The minimized, hidden window **no longer occupies the taskbar or appears in Alt+Tab**; only the tray notification-area icon remains in the hidden-icon panel, and the process keeps running in the background. After about 120 ms the worker trims the working set (measured WS≈3 MB, CPU 0 s/3 s, `visible=False`, `iconic=True`, `ex=0x190`). The title-bar **“—” button** is an ordinary system minimize to the taskbar; the taskbar button remains and Alt+Tab still works. Both minimized and tray states pause the ~250 ms periodic repaint, so CPU stays idle (see [Performance and Resource Usage](#performance-and-resource-usage)).
- Clicking the taskbar icon restores the window through the system. Tray left/double-click, Show Lumen, `/api/gui/show`, or `lumen.exe open` makes the worker call `SW_RESTORE`/`SW_SHOW`/foreground and send `Visible(true)` + `Focus`, restoring the window and title. To really quit, use tray Exit, `lumen.exe stop`, or `/api/shutdown` (or Close when tray creation failed); when exiting from a minimized state the worker restores the window first if `IsIconic` is true, then posts `WM_CLOSE`, so the process terminates normally.
- Tray events are polled by a dedicated `lumen-tray-worker` thread every 60 ms. **`gui --minimized` logon autostart** likewise has the first-frame tray worker run `enter_tray`: switch to a tool window (`WS_EX_TOOLWINDOW`, clearing `WS_EX_APPWINDOW`) → `SW_MINIMIZE` → `SW_HIDE`, so Lumen resides only in the tray without a taskbar button or desktop ghost (measured `ex=0x190`, iconic, `visible=False`, WS≈3 MB). Opening from the tray makes `worker_show` restore `WS_EX_APPWINDOW` (measured `0x40110`) and call `SW_SHOW`, with `visible=True` and normal taskbar/Alt+Tab presence; clicking X after opening from the tray switches back to `ex=0x190`, minimizes-then-hides, and tucks it into the tray again. The worker operates native windows through the HWND cached by the UI on the first frame (`raw-window-handle` 0.6), no longer enumerating windows from the worker — preventing post-reboot close/restore hangs.
- If creating the tray fails, Lumen shows the window normally and reports in the window that closing it will exit directly, so it never leaves an invisible process.

**Backend Switching and Responsiveness**

- Selecting `OpenRGB.exe` in Devices runs on a background thread so the window stays responsive: it checks the file, saves `kind=openrgb`, `host=127.0.0.1`, `manage_server=true`, `executable=<path>`, forces a sync, and lets Lumen start/connect to OpenRGB. A newly launched OpenRGB may take a few seconds before device discovery completes; click Refresh devices afterwards if needed.
- Switching back to demo mode asks for confirmation, sets `kind=mock`, and terminates the OpenRGB child that Lumen itself started. You can switch to OpenRGB.exe again at any time. Switching backends only updates config; it does **not** install autostart.
- Refresh, backend switching, device takeover/scheme switches, and Apply custom scheme run on background threads with controls disabled and a progress InfoBar. Power, global brightness/color, and schedule edits run briefly on the window thread under the Core lock. Palette dragging is local UI state only; only Apply / Apply scheme commits a color. When visible, status is refreshed about every 220 ms.
- Changing only takeover rules or per-device schemes never terminates or restarts the supervised OpenRGB process; only connection/process fields or a Mock/OpenRGB switch trigger that path.

## Performance and Resource Usage

Lumen is a small utility that lives in the system tray notification area (Windows 11 puts it by default in the hidden-icon overflow panel behind the taskbar's `^`); the title-bar “—” button performs an ordinary minimize to the taskbar. v0.2.3 corrected the close-button semantics (upper-right X tucks into the tray notification area with no taskbar button and no Alt+Tab entry); **v0.2.4 fixes the small title-bar ghost left at the desktop's lower-left corner after tucking into the tray (“Lumen · 机箱灯光管…” + `X`)**: `enter_tray` now calls `SW_HIDE` immediately after `SW_MINIMIZE`, eliminating the ghost without returning to the early direct-hide behavior that made `wgpu` spin.

### CPU and Working-Set Reclamation for Tray / Minimized States

- **Old problem:** the original implementation used `ViewportCommand::Visible(false)` to hide the window directly; with `wgpu`/DX12 on Windows a hidden window kept repainting, using about one full CPU core (5.02 s CPU in 5 s) with WS still around 367 MB. v0.2.3 switched to `WS_EX_TOOLWINDOW` + `ShowWindow(SW_MINIMIZE)` on Close, but measurements showed the minimized tool window still had `IsWindowVisible=True`, DWM `cloaked=0`, and its window rect turned into a **237×39** small title bar resting at the desktop's lower-left corner (`showCmd=2`, while the normal placement still kept the normal size) — Windows' display behavior for a minimized tool window, seen by the user as a ghost. v0.2.4 fixes this. Also, older versions relied on the tray worker calling `EnumWindows/GetWindowTextW` to find the window; after a reboot, restoring from the tray and clicking Close could hang in window enumeration, appearing as “Close does nothing” with the window frozen on screen. The HWND-cache fix from v0.2.2 is retained.
- **Close button X → system tray notification area (v0.2.4):** on `CloseRequested`, `handle_window_events` sends `ViewportCommand::CancelClose` and sets `hide_request`; the tray worker's `enter_tray` switches the window to `WS_EX_TOOLWINDOW` (clearing `WS_EX_APPWINDOW`), calls `ShowWindow(SW_MINIMIZE=6)` and then **immediately `ShowWindow(SW_HIDE=0)`**: minimizing first lets `wgpu` receive the 0×0 Resize/stop rendering, then hiding removes the small title-bar ghost at the desktop's lower-left corner, without the 100% CPU spin of the early direct `Visible(false)`. The tray icon remains in the system tray notification-area hidden-icon panel (by default behind the taskbar's `^` on Windows 11); there is no taskbar button and Alt+Tab cannot reach it, and the process keeps running in the background. After about 120 ms the worker calls `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)` to trim the working set (measured WS≈3 MB, CPU 0 s/3 s, `visible=False`, `iconic=True`, `ex=0x190`; the window rect is 237×39 but hidden, with no ghost). Non-Windows falls back to `ViewportCommand::Visible(false)`.
- **Taskbar title-bar “—” minimize button → ordinary minimize (not tray):** this is a native system minimize to the taskbar; **the taskbar button remains and Alt+Tab can still switch to it**, and clicking the taskbar button restores it through the system. Only the upper-right X sends Lumen to the tray notification area. Both ordinary minimize and tray state pause the ~250 ms periodic repaint, so CPU is idle; the close-to-tray / `--minimized` path performs working-set trimming on the worker.
- **Logon autostart `gui --minimized` (tray residency unchanged):** the first-frame tray worker runs the same `enter_tray` (tool window + minimize then hide), so there is no taskbar button (measured `ex=0x190`, iconic, `visible=False`, WS≈1.6–3 MB). Opening from the tray makes `worker_show` restore `WS_EX_APPWINDOW` (measured `0x40110`, `visible=True`, `iconic=False`, rect≈1642×1136) with normal taskbar/Alt+Tab presence; clicking X after opening from the tray switches back to `WS_EX_TOOLWINDOW` (`0x190`), minimizes-then-hides, and tucks it into the tray again.
- **Cached window handle (v0.2.2 root-cause fix, retained in v0.2.3/v0.2.4):** on the first frame the UI thread obtains the Win32 HWND through eframe `raw_window_handle` (direct dependency `raw-window-handle = "0.6"`) and stores it in `Arc<Mutex<Option<isize>>> hwnd_cache`, shared by the UI and tray worker. `enter_tray`, `worker_show`, and `worker_close` reuse the cached handle directly; `worker_show` no longer calls `find_window` to enumerate windows (`enter_tray`/`worker_close` keep a fallback only if the cache is empty). This fixes the post-reboot hang where the worker blocked in `EnumWindows/GetWindowTextW` after restore-from-tray and Close appeared unresponsive.
- **Restoring:** tray left-click/double-click, Show Lumen in the tray menu, `lumen open`, or `/api/gui/show` triggers `worker_show`: using the cached HWND it calls `SW_RESTORE`/`SW_SHOW`/`SetForegroundWindow`, then sends `ViewportCommand::Visible(true)` + `Focus` and repaints; after restoring, `visible=True`, `iconic=False`, `ex=0x40110`, rect≈1642×1136, title normal, and the taskbar button/Alt+Tab work normally. Restoring from an ordinary “—” taskbar minimize is handled by the system taskbar.
- **Real exit:** only tray Exit, `lumen stop`, or `/api/shutdown` (or Close when tray creation failed). When exiting from the hidden tray state, the worker briefly calls `worker_show` to restore and sync visibility, then posts `WM_CLOSE`; the process terminates normally (measured `alive=False`).
- **Why native window calls must run on the worker:** calling Win32 APIs such as `ShowWindow`/`SetWindowLongPtr` directly inside egui `update` re-enters the winit window procedure and deadlocks the UI thread (observed as a non-responding process). The UI thread therefore sends only egui viewport commands or sets atomic flags; native tray entry, restore, trimming, and quit run on `lumen-tray-worker`.
- **Startup working-set trim:** about 3 seconds after startup, once the window and `wgpu` initialization are stable, the tray worker trims the working set once more; even a directly visible startup stays at tens of MB resident.
- If tray creation fails, `gui --minimized` keeps the window visible with a top notice; closing then exits directly, never leaving an invisible process.

### Measurements (Working Set)

Environment: v0.2.4 isolated Mock window-lifecycle debug verification plus prior release observations; Windows x64, `wgpu` DX12; figures from Task Manager / Working Set. Different GPUs/drivers, desktop resolution/refresh rate, Windows versions, and runtime states can differ.

| State | Measured | Notes |
| --- | --- | --- |
| Window visible (normal running) | WS ≈ 15–30 MB; `visible=True`, `iconic=False`, `ex=0x40110`, rect≈1642×1136 | Varies with page/usage; the old hidden-window approach had WS ≈ 367 MB, private ≈ 408 MB |
| Click upper-right X → system tray notification area | WS ≈ 1.6–3 MB; CPU ≈ 0 s / 3 s; `alive=True`, `iconic=True`, `visible=False`, `ex=0x190`, rect=237×39 (hidden, no ghost) | `WS_EX_TOOLWINDOW`, no `WS_EX_APPWINDOW`; absent from taskbar/Alt+Tab; `SW_MINIMIZE` then `SW_HIDE`; working set trimmed after ~120 ms |
| `gui --minimized` start / tray residency | WS ≈ 1.6–3 MB; `iconic=True`, `visible=False`, `ex=0x190` | Tool window, no taskbar button; opening from tray restores `visible=True`, `ex=0x40110` |
| Taskbar “—” ordinary minimize | CPU idle (~250 ms periodic repaint paused) | Taskbar button kept, Alt+Tab still works; no tool-window switch |
| Reopen (from tray) | Reloaded on demand to visible level (~15–30 MB); `iconic=False`, `visible=True`, `ex=0x40110`, rect≈1642×1136 | After `lumen open`: title normal, taskbar/Alt+Tab restored |
| OpenRGB process reference | WS ≈ 33 MB, private ≈ 10.7 MB | Same environment |
| v0.2.5 release file | 12,498,944 bytes, SHA-256 `e5934bb1bcf7801e7ff477fe7029d1cfe9927027a16cefd5ba2a469ee59a4039` | Final release binary |

**v0.2.4 isolated Mock debug verification:** normal `gui` start → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` → `alive=True iconic=True visible=False ex=0x190 rect=237×39` (hidden, no desktop ghost), WS≈3 MB, CPU 0 s/3 s → `lumen open` → `iconic=False visible=True ex=0x40110 rect=1642×1136` restored normally → close again → `iconic=True visible=False ex=0x190` → `lumen stop` → `alive=False`.

### How to Read These Numbers

- CPU in the table is a **single-core percentage**; different GPUs/drivers, desktop resolution/refresh rate, Windows versions, page content, and lighting state produce different values.
- **A much smaller Working Set (resident physical memory) does not mean private commit shrank.** After close-to-tray / minimize, Lumen's private commit / Commit size remains about **400 MB**, mostly reserved by `wgpu`/DX12 and the GPU driver/render stack. This is virtual commit and driver reservation, not resident physical memory; Task Manager still shows about 400 MB under “Commit size”, which is expected. **Do not** read “WS ≈ 1.6–3 MB” as “total memory is only 3 MB” or “private memory dropped to 3 MB”.
- Trimming the working set only pages out/reclaims pages not currently needed; reopening the window faults them back in on demand, so WS rises to the visible level (about 15–30 MB).
- These optimizations and measurements target the Windows `wgpu`/DX12 path; Linux/macOS use the viewport-hidden fallback (Win32 tray/working-set helpers are no-ops) and were not measured equivalently.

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
| `lumen.exe gui [--minimized]` | Start the native window | With an existing instance, shows it and exits. Otherwise `--minimized` creates the window normally, then the first frame has the tray worker minimize it into the tray as a tool window, occupying only the system tray and no taskbar button (different from manually clicking Close, which minimizes to the taskbar; if the tray fails, the window stays visible). |
| `lumen.exe open` | Show the desktop window | No options (no `--no-open`, no `web` alias). If running, posts `/api/gui/show`; if not, starts a visible window. If the background instance is headless `daemon`, reports an error and asks you to `lumen stop` first. |
| `lumen.exe init [--demo] [--force]` | Only create a config file | Does not start the UI/backend or install autostart. Keeps an existing file unless `--force`; `--demo` writes the Mock backend. |
| `lumen.exe install [--openrgb-path <PATH>] [--demo] [--no-start]` | One-step install | Creates/updates config, installs autostart, and unless `--no-start` starts minimized to the tray (`gui --minimized`). No `--no-open`. `--openrgb` is an alias of `--openrgb-path`. |
| `lumen.exe uninstall` | Quit and remove autostart | Stops the running UI/background service; removes both the HKCU Run value and the scheduled task if present; keeps config, state, and logs; does not guarantee closing OpenRGB. |
| `lumen.exe start` | Start in the background tray | Starts with `gui --minimized` and sends it to the system tray (minimized tool window, no taskbar button); no browser; reuses a running instance. Show the window with `lumen open` or the tray icon; closing it afterwards minimizes to the taskbar. |
| `lumen.exe stop` | Quit Lumen | Posts `/api/shutdown`, so window, tray, background API, and scheduler exit together; does not terminate supervised OpenRGB. |
| `lumen.exe restart` | Restart Lumen | `stop` then `start` (tray-resident, no window shown). Use after changing the server port. |
| `lumen.exe status [--json]` | Show status | The instance must be running. `--json` outputs machine-readable JSON and adds `autostart`. |
| `lumen.exe daemon` | Run a **headless** foreground daemon | Advanced server/debug use only; no window or tray. In this mode `/api/gui/show` returns `409`. Daily desktop use: run `lumen.exe` instead. |
| `lumen.exe on` / `lumen.exe off` | Manual global on / off | Instance must be running. Manual override starts and uniformly covers **all controlled devices** if the automatic plan is mixed (some devices on, some off), or if the manual direction does not fully match the pure automatic plan; it lasts until the next real arrival of any enabled rule. Only manual on while Auto is all-on, or manual off while Auto is all-off, leaves/stays in Auto. Manual on colors each device by its own scheme; manual off makes all controlled LEDs black (including Custom and Keep-off devices). |
| `lumen.exe toggle` | Toggle global power | Flips from the last successfully applied state. |
| `lumen.exe auto` | End manual override, restore Auto | Immediately syncs to each controlled device's targeted automatic schedule; does not reset global or per-device color/brightness/schemes. |
| `lumen.exe brightness <1-100>` | Set **global** brightness | Writes `[lighting]`; affects only Inherit controlled devices, never overwrites custom schemes. Applies immediately when on; saved for next on when off. |
| `lumen.exe color <#RRGGBB>` | Set **global** static color | `#` optional, e.g. `lumen.exe color "#FF8800"`; saved uppercase; affects only Inherit controlled devices, never overwrites custom schemes. Saved for next on when off. |
| `lumen.exe devices` | List discovered devices, takeover state, and scheme | Columns: Status / LEDs / Scheme / Kind / Vendor / Device. Controlled devices show Inherit, Custom `#XXXXXX N%`, or Keep off; uncontrolled devices show `-`. **Connects to the backend directly**, not through the running instance. OpenRGB must be running (with supervision, start `lumen.exe` / `lumen.exe start`, or launch OpenRGB manually). |
| `lumen.exe schedule list` | List schedule rules | Reads from the running instance if present; otherwise prints config contents. The CLI table does not currently show a scope column; check the rule card in the GUI or `schedules[].targets` / `targets_label` in `status --json`. |
| `lumen.exe schedule add --name <NAME> --action <on or off> --at <HH:MM> [--days <...>] [--targets "Device A,Device B"]` | Add an enabled rule | `--days` defaults to `all`; accepts `all` / `weekdays` / `weekend` or comma-separated `mon,tue,wed,thu,fri,sat,sun`. `--targets` is a comma-separated list of device names or `vendor name` patterns supporting `*`/`?`, case-insensitive; omitted means all controlled devices. At most 64 entries, each non-empty, ≤160 characters, no control characters, no case-insensitive duplicates; saved sorted lowercase. |
| `lumen.exe schedule remove <NAME>` | Delete a rule by name | Case-insensitive name match. |
| `lumen.exe schedule enable <NAME>` | Enable a rule | Same name matching. |
| `lumen.exe schedule disable <NAME>` | Disable a rule | Same; disabled rules are ignored by evaluation. |

Notes: `schedule add/remove/enable/disable` edit `config.toml` directly when no live instance exists (and say “takes effect on next start”); with a live instance they go through the API immediately. `on/off/toggle/auto/brightness/color/status` report “daemon not running or unreachable” without a live instance; start Lumen with `lumen.exe`, `lumen.exe open`, or `lumen.exe start`.

**Editing an existing rule**: use the Edit button on the GUI Schedule page, or `PUT /api/schedules/{index}` with a full rule JSON body (may include `targets`). The CLI currently has no `schedule edit` subcommand (delete and re-add with `schedule add` if you must stay in the CLI). `PATCH /api/schedules/{index}` still changes only `enabled`.

Per-device takeover and schemes are changed in the GUI Devices page or by editing `[[backend.device_settings]]`; the CLI exposes final state through `lumen devices` and `status --json` (`devices[]` with `selected`, `scheme`, `scheme_color`, `scheme_brightness`, plus `auto_on` / `desired_on` for controlled devices).

Examples:

```powershell
lumen.exe schedule add --name "Good night" --action off --at 23:30 --days weekdays
lumen.exe schedule add --name "Weekend morning" --action on --at 09:00 --days weekend
lumen.exe schedule add --name "Fan off only" --action off --at 22:30 --targets "演示机箱风扇 ×3"
lumen.exe schedule list
lumen.exe schedule disable "Good night"
lumen.exe schedule enable "Good night"
lumen.exe schedule remove "Good night"
lumen.exe status --json
```


## Timing Semantics and Manual Override

### Each Controlled Device Follows the Most Recent Rule That Applies to It

- Each enabled rule triggers once at its local `HH:MM` on the selected weekdays. Lumen uses the **system local time**; there is no separate timezone setting.
- Each rule may carry `targets`: an array of device names or `vendor name` patterns supporting `*`/`?`, case-insensitively. An omitted or empty `targets` means **all controlled devices**. Only enabled rules whose `targets` match a device participate in that device's evaluation.
- For each controlled device, its automatic target is the action of the **most recent applicable enabled trigger at or before now**. If no rule applies (no rules, all disabled, or none matches it), that device defaults to **on**.
- Default rules are daily `23:30` off and `07:00` on with empty targets, so they apply to every controlled device and overnight behavior is natural: off from `23:30`, on from the next `07:00`. No separate end time is needed.
- Boundaries are inclusive: at `23:30:00` the target is already off; at `07:00:00` it is already on.
- **An on/off conflict in the same minute resolves to off** for that device: if both an applicable on and off rule are enabled at `23:30`, the result is off.
- Same-named devices (for example two `ENE DRAM` DIMMs) match the same target and take effect together; they cannot be distinguished by name.

Example with the default two daily rules (empty targets):

| Local time | Automatic target | Reason |
| --- | --- | --- |
| `23:29` | On | The applicable recent trigger is `07:00` on (today or yesterday) |
| `23:30` | Off | The applicable recent trigger is today's `23:30` off |
| Next day `02:00` | Off | The recent trigger is still yesterday's `23:30` off |
| Next day `07:00` | On | The recent trigger is today's `07:00` on |

### Targeted Rule Example

Keep the global daily `23:30` Off and `07:00` On, and add a `22:30` Off rule for one fan only (`targets = ["*风扇*"]` or the full device name):

| Local time | Matching fan | Other controlled devices | Explanation |
| --- | --- | --- | --- |
| `22:29` | On | On | The most recent applicable rule is `07:00` On for both |
| `22:30` | Off | On | The targeted Off affects only matching devices; others still follow their `07:00` On |
| `23:30` | Off | Off | Global Off has empty targets and applies to every device |
| Next day `07:00` | On | On | Global On applies to every device |

Targets are not mutually exclusive groups: a device can match several rules and still follows “most recent applicable rule, with off winning same-minute ties”. A global rule does not override a device's more recent targeted rule, and a targeted rule never changes non-matching devices.

### Weekday / Weekend Example

These three rules (empty targets, applying to all controlled devices) mean “off every day at 23:30; on at 07:00 on weekdays and at 09:00 on weekends”:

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

Following “the most recent applicable trigger at or before now”: Friday `23:30` off → Saturday `09:00` on → Saturday `23:30` off → Sunday `09:00` on → Sunday `23:30` off → Monday `07:00` on.

> **Common trap:** with only two **weekday-only** rules (weekday `23:30` off and weekday `07:00` on, both with empty targets), Friday `23:30` turns off and there is no enabled trigger over the weekend, so the most recent applicable trigger remains Friday's off. Lights stay **off until Monday `07:00`**; they do not automatically light up on the weekend. To stay lit or turn on later on weekends, schedule weekend on/off rules (for example weekend `09:00` on above).

### Sleep, Shutdown, and Catch-Up

- The scheduler wakes every **300 ms**; there is no separate timer thread and **no OS sleep/wake notification integration**. Lumen does not execute while the PC sleeps, hibernates, or is off.
- After wake or startup, each device catches up in one step using “the most recent applicable trigger that has already occurred”; intermediate events are not replayed. With the default rules and sleep at `23:00`:
  - wake at `02:00` → the most recent applicable trigger is `23:30` off, so lights turn off;
  - wake at `09:00` → the most recent applicable trigger is `07:00` on, so lights stay on.
- Startup runs an immediate “startup sync” that puts hardware into the expected current state. If scheduled points passed while Lumen was not running, it catches up to the most recent one and logs it (more than 15 seconds late is marked “caught-up missed schedule” in Chinese).

### Manual Override: Enters Only When It Differs From the Pure Automatic Plan; Ends Only at a Real Arrival

- `lumen.exe on` / `off` / `toggle`, the Overview power switch, and tray Turn On/Off are manual power commands. Lumen first computes the **pure automatic plan** (each controlled device by its own most recent applicable rule):
  - manual **on** matches the plan exactly only when **all** controlled devices are on in the automatic plan;
  - manual **off** matches exactly only when **all** controlled devices are off in the automatic plan;
  - if the automatic plan is mixed (some devices on, some off), neither manual on nor manual off matches it.
- On an exact match Lumen stays in or returns to Auto (`override = null`). Otherwise it enters **manual override** (`mode = "manual"`, `override = "on"` or `"off"`), which **uniformly covers all controlled devices**: manual on lights every controlled device according to its own scheme; manual off writes all of them black.
- Manual override applies immediately and persists until **any enabled rule's next scheduled time actually arrives** (the earliest real arrival across all enabled rules, not only one device). On arrival, override is cleared, each device's automatic plan is re-applied, and Lumen returns to Auto (even if the new action equals the manual value). `lumen.exe auto`, **Restore Auto** in the window, or **Restore Auto** in the tray clears it immediately and syncs to the per-device automatic plan.
- **Editing rules never clears manual override.** Lumen persists `last_tick_at`, the previous evaluation time. A trigger counts as a real arrival only when its time falls after `last_tick_at` and at or before the current time, among enabled rules. Adding, **editing** (including name/action/time/weekdays/enabled state/`targets`), deleting, or otherwise changing rules does not end override and is never treated as an arrival, even if the “most recent point” identity changes.
  - Example: after switching lights off manually at `22:05`, add a daily `12:00` on rule (today's `12:00` already passed). Editing is not an arrival: lights stay manually off; only when **tomorrow's `12:00`** actually arrives does manual override end and the automatic plan resume.
  - Editing or adding a targeted rule likewise does not clear manual override. When not in manual override, editing rules immediately updates the per-device automatic plan (without mislabeling the edit as a scheduled trigger).
- Manual override is persisted in `state.json`. Across a Lumen restart: if any enabled trigger time passed while Lumen was not running, startup treats it as a real arrival, ends override, and catches up each device to its latest applicable point; if no trigger passed, manual override survives the restart.
- Brightness/color changes are not power manual override: they update config and do not change `mode`. While lights are off they are saved and take effect at the next on.
- Manual off also works when there are **no enabled rules** (each device's automatic target is on, so off enters manual override). It lasts until `lumen auto` or an enabled rule's time actually arrives.

### Global and Per-Device Status Fields (`status --json`)

- Top-level `on`: aggregate of the last successfully applied frame — `true` when **at least one controlled device's target is on** (so it remains `true` when only some devices are off by schedule); `false` when no controlled device's target is on. It does not mean every device is lit.
- Top-level `auto_on`: whether at least one controlled device is on under the pure automatic plan (ignoring manual override). `desired_on`: whether at least one is on under the current effective target (manual on/off when override is active, otherwise the automatic plan). Actual emission still depends on each device's `off` scheme and backend health.
- Top-level `in_sync`: `backend_ok` and the last successfully applied complete frame equals the current target frame. The complete frame includes the global power, color, brightness, and each device's power target (`device_power`), so mixed plans participate in the comparison.
- `devices[]` entries with `selected=true` add `auto_on` (that device's pure automatic target) and `desired_on` (that device's current effective target: the manual on/off value while override is active, otherwise its `auto_on`). These describe **schedule/manual power targets**; an `off` scheme still writes final LEDs black, and Custom only changes color/brightness. Uncontrolled devices do not include these fields.
- `schedules[]`, `current_event`, and `next_event` add `targets` (raw string array) and `targets_label` (summary). An empty `targets` displays “全部设备” (All devices); one or two entries are joined with “、”; more than two use “<first> 等 N 台设备” (meaning “<first> and N devices total”). Labels are localized Chinese; use `targets` for scripts. The CLI `schedule list` table does not print the scope column; use the GUI rule card or `status --json`.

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

- `*` matches any sequence and `?` matches one character, case-insensitively. `include`, `exclude`, and `device_settings.key` all try matching both the **device name** and `"vendor name"` (one space). For example `"*argb*"` can match a name containing ARGB, while writing the full `vendor name` restricts the match to that vendor.
- Category names come from OpenRGB device-type mapping: `0→Mainboard`, `1→RAM`, `2→GPU`, `3→Cooler`, `4→LED Strip`, `5→Keyboard`, `6→Mouse`, `7→Headset`, `8→RAM Stick`, `9→Game Controller`, `12→Case`, `13→Power Supply`, `14→Monitor`, `15→Laptop`, `16→Case Fan`, anything else → `Other RGB Device`. The config uses the Chinese labels (`主板`, `内存`, `显卡`, `散热器`, `灯带`, `键盘`, `鼠标`, `耳机`, `内存条`, `游戏手柄`, `机箱`, `电源`, `显示器`, `笔记本`, `机箱风扇`, `其他 RGB 设备`). Use the kind shown in the GUI or `lumen devices`.
- Global filtering: `included = (include and include_kinds are both empty) OR any include match OR kind matches include_kinds`; `excluded = any exclude match`; `base = included && !excluded`. Then `[[backend.device_settings]]`'s `enabled` has the final say: `true` forces takeover (even if excluded or the kind is not selected), `false` forces exclusion (even if the default kinds or `include` would match), and omission follows `base`. So `exclude` outranks `include`/`include_kinds`, but an explicit per-device `enabled` outranks all three.
- Defaults are `include = []` and `include_kinds = ["主板","机箱","机箱风扇","灯带","电源","散热器"]`, so only chassis/mainboard-class lighting is controlled. GPUs, RAM, keyboards, mice, and controllers still appear in the device list but are not written. To control all devices, set `include_kinds = []` and keep `include = []`; for a name-only whitelist, set `include_kinds = []` and provide `include`.
- **Devices without a `Direct` or per-LED (`Per-LED`) mode must be excluded or have takeover disabled** (`exclude`, `enabled=false`, or turning off Takeover in the GUI). Before writing, Lumen checks every controlled device — including devices with scheme `off`. If any lacks a directly controllable mode, the entire write fails and no device is written; the log/status names the device. The OpenRGB backend prefers a mode named `Direct` (case-insensitive), otherwise the first mode with the per-LED color flag.
- Turning takeover off only makes Lumen **stop writing** to that device; it does not paint it black. To keep a device dark while Lumen still manages it, leave it controlled and choose scheme `off`. Examples: `include = ["*RGB*"]` adds devices whose names contain RGB (default kinds still apply unless `include_kinds = []`); `exclude = ["*键盘*"]` (or `"*Keyboard*"` for English names) excludes keyboards; `exclude = ["*Memory*"]` excludes specific RAM sticks.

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
| `targets` | string array | `[]` | Device names or `vendor name` patterns, case-insensitive, supporting `*`/`?`. Omitted or empty = **all controlled devices**. At most 64 entries; each trimmed entry must be non-empty, ≤160 characters, contain no control characters, and be unique case-insensitively; saved sorted by lowercase. |

Notes:

- `[[schedules]]` can appear multiple times. For each controlled device, the automatic target is the action of the most recent triggered enabled rule whose `targets` match it; with no applicable rule (no rules, all disabled, or none matches) that device defaults to on. Same-minute conflicts still resolve to off.
- `targets` tries both the device name and `"<vendor> <name>"`. Two same-named devices (such as two `ENE DRAM` DIMMs) both match one `targets` entry; wildcards can cover a group. Adding/editing rules validates target count, empty entries, control characters, and duplicates.
- Existing rules can be edited in the GUI Schedule page or via `PUT /api/schedules/{index}`; editing never clears manual override and is not treated as a scheduled arrival.
- Hand-edited `action`, `kind`, and `days` must use the lowercase values above; invalid enums, non-UTF-8 content, out-of-range numbers, duplicate names, empty weekdays, and similar errors are rejected.
- Unrecognized keys are not part of the config model; serde currently ignores unknown fields, so do not expect a typo in a key to fail. Check `daemon.log`, `lumen.exe status`, or the GUI after editing.
- `[[backend.device_settings]]` keys must be unique case-insensitively, `mode` accepts only `inherit`/`custom`/`off`, and `color`/`brightness` must be valid in every mode.
- Changing schedules, lighting, backends, or device schemes through the CLI, native GUI, or API rewrites the config as normalized TOML and **drops hand-written comments**.
- [config.example.toml](config.example.toml) includes the default six `include_kinds`, `server_args = ["--server"]`, a commented `[[backend.device_settings]]` example, and a commented targeted schedule using `targets`. `lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` or GUI selection writes the real OpenRGB path automatically. If you copy the example and run OpenRGB yourself, set `manage_server = false`.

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

   Administrator privileges are needed to register `HIGHEST`; on success the admin terminal reports “highest privilege, can access USB lighting devices normally”. Since v0.2.5, after `schtasks /Create` succeeds, `install` also calls `apply_task_limits()`: `schtasks /Query /TN "Lumen Lighting Daemon" /XML` exports the task XML → `patch_task_xml` replaces `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>` with `PT0S` (unlimited), adds `<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>` when absent, and changes `StopIfGoingOnBatteries` / `DisallowStartIfOnBatteries` from true to false → the XML declaration is switched to UTF-16 and written as a UTF-16LE+BOM temp file → `schtasks /Create /TN ... /XML <temp> /F` re-registers it and the temp file is removed. If rewriting fails, `install` returns an error asking you to rerun it as administrator instead of silently leaving the 72-hour limit; the success message now says “no runtime limit, automatic restart on failure”. If an old HKCU Run value existed from an earlier ordinary install, registering the task removes it to avoid duplicate startup.
2. **Fallback:** if highest-privilege task creation fails and no task with that name exists, `lumen install` writes the current-user startup value directly through the Win32 Registry API: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value name `Lumen`, type `REG_SZ`, data equal to the quoted command above (no shell, no `reg.exe`). Ordinary privileges suffice; the output warns that OpenRGB may not see USB devices and that rerunning `lumen install` from an **administrator terminal** upgrades to the highest-privilege task.
3. **Existing ordinary task:** if the task exists but this attempt at creating a highest-privilege one fails, the existing task is kept and any duplicate Run value is removed; the output asks you to rerun `lumen install` as administrator to upgrade.
4. **Status (v0.2.1 fixes privilege misreporting on localized Windows):** `lumen status` / `lumen status --json` (`autostart`) checks the task first and reports `Windows 计划任务（登录时触发）` (Windows scheduled task, at logon). Highest privilege is determined from the task XML returned by `schtasks /Query /TN "Lumen Lighting Daemon" /XML`: `<RunLevel>HighestAvailable</RunLevel>` (also accepting `<RunLevel>Highest</RunLevel>`), instead of relying on localized “Highest”/“最高” text, which could make a highest-privilege task look ordinary on Chinese Windows. The highest-privilege `detail` is `已安装，使用最高权限运行`; ordinary privilege reports `已安装，使用普通权限运行`. Without a task it checks HKCU Run (`Windows 当前用户启动项（HKCU Run）`, detail `已安装，普通权限（登录时启动到系统托盘）`). The Settings page's Autostart card uses the same check as the CLI. If neither exists, autostart is not installed. Run duration and restart policy are not included in the `status` summary; inspect `ExecutionTimeLimit` and `RestartOnFailure` with `schtasks /Query /TN "Lumen Lighting Daemon" /XML`.
5. **Uninstall:** `lumen uninstall` stops Lumen via the actual port, then removes the HKCU Run value if present and the `Lumen Lighting Daemon` task if present. Any failure is collected into an error asking you to retry as administrator. A normal uninstall keeps config, state, and logs.

- Logon launches the **native desktop GUI process** (`gui --minimized`), not headless `daemon`: the window is created normally and the first-frame tray worker runs `enter_tray` (tool window → minimize → hide), so it **resides only in the tray without a taskbar button or desktop ghost** (measured `ex=0x190`, iconic, `visible=False`, WS≈1.6–3 MB) while scheduling and tray controls work; opening from the tray restores `WS_EX_APPWINDOW` (`0x40110`, `visible=True`), and clicking X afterwards tucks it into the tray again (minimize-then-hide, back to `0x190`).
- The autostart command uses absolute paths captured at `install` time. Move the exe or config and run `install` again.
- No `.bat` / `.ps1` scripts and no pre-login Windows service are installed; task/Run entries trigger only after user logon.
- If OpenRGB cannot see USB lighting: check whether `autostart.mechanism` in `lumen status --json` is HKCU Run. If so, rerun `lumen.exe install` in an **administrator terminal** for the same user (with an existing config you can rerun `install` directly, or pass `--openrgb-path` again) to upgrade to the highest-privilege task. When elevating, make sure the terminal still belongs to the same logged-in user.
- Current formal installation and v0.2.1 real-machine result: the scheduled task `Lumen Lighting Daemon` is `State=Ready` with `Principal.RunLevel=Highest`, and HKCU Run has no `Lumen` value. After actually deploying v0.2.1, the autostart line of `lumen status` reads `Windows 计划任务（登录时触发） · 已安装，使用最高权限运行` (scheduled task at logon, installed and running with highest privileges), and Settings shows highest privilege. Autostart on an actual logoff/logon is still not exercised.
- Current real-machine status: the task was successfully registered as `Lumen Lighting Daemon` with `State=Ready` and `RunLevel=Highest`, action `lumen.exe --config ... gui --minimized`, and the old HKCU Run value was removed automatically. **A logoff/logon autostart run has not yet been exercised.** The HKCU Run fallback was smoke-tested on a `%LOCALAPPDATA%` copy.
  - **Windows Task Scheduler default 72-hour run limit (fixed in v0.2.5):** `schtasks /Create /SC ONLOGON /RL HIGHEST` writes `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>` by default. After 72 hours of continuous running, Task Scheduler terminates Lumen directly: this is not a graceful exit, so `daemon.log` contains neither “received exit command” nor panic/crash records and `state.json` stops at the last scheduled action; the OpenRGB process Lumen started may remain alive as an orphan, and scheduled lighting stops (no log at the next expected time). Typical evidence: Task Scheduler `LastTaskResult=267014` (`0x41306`, task terminated), `ExecutionTimeLimit=PT72H`, and task start time + 72 hours falls between the last log and the next scheduled log. New installations/re-registrations in v0.2.5 no longer have this limit and enable restart on failure (above).
  - **Upgrading/re-registering existing tasks:** replacing `lumen.exe` alone does not rewrite an existing task; an old task still gets terminated by PT72H. Rerun `lumen install` from an administrator terminal (existing config is preserved; only OpenRGB backend fields and autostart are updated), or in the Settings page's Autostart card click Disable then Enable (Lumen must be running as administrator to register a highest-privilege task; otherwise it falls back to HKCU Run; alternatively run `lumen install` as administrator). After re-registering, check `ExecutionTimeLimit=PT0S`, `RestartOnFailure` (`Interval=PT1M`, `Count=3`), and `RunLevel=Highest`.
  - **v0.2.5 existing-task real-machine verification:** The v0.2.5 installed build ran `lumen install --no-start` (UAC-elevated re-registration; the existing `config.toml` had the same hash before and after and was not rewritten). The re-registered task `Lumen Lighting Daemon` measured: `ExecutionTimeLimit=PT0S`, `RestartCount=3`, `RestartInterval=PT1M`, `StopIfGoingOnBatteries=False`, `DisallowStartIfOnBatteries=False`, `MultipleInstances=IgnoreNew`, `RunLevel=Highest`, `State=Running`. After old orphan OpenRGB processes were cleaned up, the task was formally started with `Start-ScheduledTask`: both Lumen v0.2.5 and its supervised OpenRGB child ran, `LastTaskResult=267009` (`0x41301`, running); startup caught up the missed 07:00 turn-on schedule; API status reported `version=0.2.5`, `on=true`, `mode=auto`, `in_sync=true`, `selected=4/4`, `leds=321`, `color=#B2E6F7`, `brightness=100`.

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

- Closing the window normally (upper-right X) **tucks Lumen into the system tray notification area** (v0.2.4): the window becomes a tool window and is minimized then hidden (`SW_MINIMIZE` → `SW_HIDE`); neither the taskbar nor Alt+Tab shows Lumen, and no small title-bar ghost remains at the desktop's lower-left corner. Only a tray notification-area icon remains in the hidden-icon panel (by default behind the taskbar's `^` on Windows 11), and the process keeps running in the background without exiting. Tray left/double-click, Show Lumen, or `lumen.exe open` restores the window, taskbar button, and Alt+Tab entry. The title-bar “—” button is an ordinary minimize to the taskbar (taskbar button and Alt+Tab kept).
- **Small title-bar ghost at the desktop's lower-left corner after tucking into the tray (“Lumen · 机箱灯光管…” + X) (fixed in v0.2.4):** Windows still reports a minimized tool window as `IsWindowVisible=True` with DWM `cloaked=0`, and its window rect becomes a 237×39 small title bar resting at the desktop's lower-left corner (`showCmd=2`, while normal placement keeps the normal size). v0.2.4 makes `enter_tray` call `SW_HIDE` immediately after `SW_MINIMIZE`: minimizing first lets `wgpu` receive the 0×0 Resize/stop rendering, then hiding removes the ghost without returning to the early direct-hide 100% CPU spin. The tray notification-area icon remains, and the working set is trimmed after about 120 ms (measured `visible=False`, `iconic=True`, `ex=0x190`, WS≈3 MB, CPU 0 s/3 s). **Clicking Close does nothing / the window freezes but stays on screen after a reboot (root-cause fix retained from v0.2.2 through v0.2.4):** older versions relied on the tray worker calling `EnumWindows/GetWindowTextW` to find its own window; after a reboot, restoring from the tray and clicking Close could hang in window enumeration, so close/restore signals were not processed and the window stopped repainting while staying visible. The fix: the UI thread caches the Win32 HWND on the first frame via `raw_window_handle`, and `enter_tray`/`worker_show`/`worker_close` reuse the cached handle without enumerating windows from the worker. See [Performance and Resource Usage](#performance-and-resource-usage) and [Development and Testing](#development-and-testing) for the isolated Mock debug results.
- `lumen install`, `lumen.exe start`, and logon autostart are tray-resident (`gui --minimized`) by design and do not pop a window. Lumen still creates the window normally, then the first frame has the tray worker switch it to a tool window → minimize → hide (no taskbar button, no desktop ghost); click the tray or run `lumen open` to show it. Clicking X after opening from the tray tucks it into the tray notification area again (minimize-then-hide, not an ordinary minimize to the taskbar; use the title-bar “—” for that).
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
- **RAM (such as `ENE DRAM`)**: first confirm PawnIO is installed and OpenRGB runs as administrator, then enable takeover in Devices or use `key = "ENE DRAM"`. On this machine two same-named `ENE DRAM` DIMMs both match one key; see [RAM troubleshooting](#ram-lighting-does-not-appear--ene-dram-not-detected).
- Check `include_kinds` / `include` / `exclude`: `include_kinds` and `include` are OR-ed, `exclude` outranks both, and a per-device `enabled` overrides all global rules. Confirm the effective config in the Devices page or via `devices[]` in `lumen.exe status --json` (`selected`, `scheme`, `scheme_color`, `scheme_brightness`). After saving config, wait about 1 second for hot reload or click **Refresh devices**; changing only takeover/schemes never restarts OpenRGB.
- If OpenRGB sees devices but Lumen reports “no RGB devices found”, a permission error, or “no devices controlled”: check OpenRGB detection/drivers and privileges, and make sure at least one device is controlled (`lumen devices` prints a hint to check `include_kinds` / `include` / `exclude` / `device_settings`). Run Lumen as administrator or upgrade to the highest-privilege task if needed.

### A Per-Device Scheme Does Not Apply / Device Stays Dark / Keep Off vs. Cancel Takeover

- Schemes apply only to **controlled** devices. In the Devices page turn on **Takeover** for that device, then choose Inherit / Custom / Keep off. For Custom, choose a color and brightness and click **Apply scheme** (or save config and wait for hot reload).
- **Keep off** is a scheme while still controlled: when the global light is on, the device is written black; on global/manual off it is also black. It does not stop controlling the device or affect other devices or schedules. If you simply do not want Lumen to touch a device, turn **Takeover** off: Lumen stops writing it, but its lights keep their previous state and are not automatically turned off.
- **Custom** uses only that device's `color`/`brightness`, independent of global color/brightness. Changing global color/brightness does not overwrite its saved scheme. If custom color does not appear or the device stays dark while global lights are on, first check `lumen devices`: the device must be Controlled and its scheme must be Custom `#XXXXXX N%`. Then check whether global lights or manual override are off, whether a **targeted schedule rule** turns that device off (`desired_on=false` in `status --json` or the rule's scope in the GUI), and whether the backend reports an error. If you used the palette, make sure you clicked **Apply scheme** (dragging only updates the preview and HEX input).
- `[[backend.device_settings]]` accepts only `inherit`/`custom`/`off` for `mode`. `key` must match the device name or `vendor name` (exact matches first, then wildcards), and `color`/`brightness` must be valid. A validation failure keeps the previous config; see `daemon.log`.

### Device Has No Direct Mode / Some Devices Cannot Be Controlled

- Errors/logs look like: device “XXX” has no Direct or per-LED mode and cannot be controlled in software.
- Do any of: turn off its **Takeover** toggle in Devices; set `enabled = false` for it in `[[backend.device_settings]]`; or add it to `backend.exclude` (wildcard against device name or `vendor name`, e.g. `exclude = ["*XXX*"]`). Save and wait about 1 second for hot reload, or click **Refresh devices**. **Choosing Keep off does not exclude it**: it is still controlled and needs a Direct/per-LED mode to write black.
- Lumen validates all controlled devices before writing: if any lacks a directly controllable mode, no frame is written. Remove or disable the uncontrollable devices so the others can be controlled. Whether a device offers a per-LED mode depends on the OpenRGB driver/hardware mode; Lumen cannot invent one.

### RAM Lighting Does Not Appear / ENE DRAM Not Detected

- **Privileges and driver:** on Windows, OpenRGB reaches DDR5 RAM lighting (for example ENE controllers) over SMBus/I2C. If OpenRGB logs `Could not open PawnIO` or an SMBus interface initialization failure, PawnIO is missing or OpenRGB lacks privileges. OpenRGB must run as administrator: Lumen's `HIGHEST` logon scheduled task starts supervised OpenRGB with highest privileges; launching Lumen/OpenRGB from an **ordinary terminal** may not detect RAM lighting.
- **PawnIO is a third-party driver, not bundled with Lumen.** Download it only from the official [pawnio.eu](https://pawnio.eu/). This deployment installed **PawnIO 2.2.0**: installer file `PawnIO_setup.exe`, code signature Valid (signer `namazso.eu`), actual silent install arguments `-install -silent`, installed by default to `C:\Program Files\PawnIO`. After installing/updating, restart OpenRGB (with supervision, exit Lumen from the tray and start it again, or let Lumen restart its old OpenRGB), then click Refresh devices in Lumen.
- **Uninstall PawnIO:** run `PawnIO_setup.exe -uninstall -silent`, or uninstall “PawnIO 2.2.0” in the Windows installed-apps list. Check whether other software depends on it before removing it.
- **Take over RAM in Lumen:** detected DIMMs have kind `RAM` (Chinese `内存`), which is not among the default six categories. Enable Takeover for them in the Devices page, or add `key = "ENE DRAM"`, `enabled = true`, `mode = "inherit"` to `[[backend.device_settings]]` (optionally with `color`/`brightness`). This machine has two RGB DDR5 memory modules; both RGB DDR5 DIMMs are reported by OpenRGB as the same `ENE DRAM` name (8 LEDs each), so one key controls both. Same-named devices cannot be selected separately by name.
- **Compatibility boundary:** only this machine's two RGB DDR5 DIMMs have been verified as ENE DRAM and written by Lumen (4 of 6 devices selected, 321 LEDs, `in_sync=true`). Other brands, capacities, DDR4/DDR5 modules, or controllers may or may not be supported by OpenRGB/PawnIO; no guarantee is made.

### Case ARGB Fans/Strips Do Not Light or Turn Off (Zone Reports 0 LEDs)

- **Symptom:** the mainboard's own LEDs respond, but case ARGB fans/strips ignore Lumen's on/off and color changes and stay lit after `lumen off`.
- **Root cause:** OpenRGB may report the motherboard's `Addressable RGB Header 1/2/3` (and similar) ARGB zones with **0 LEDs** (zone maximum `leds_max=500`, but current `leds_count=0`). Lumen writes only the LEDs OpenRGB actually reports, so those zones receive no commands. Before the fix this machine's mainboard reported only 1 onboard LED (plus 4 on the GPU), so case ARGB never changed — the cause of “turning lights off has no effect”.
- **Fix:** use **Resize Zones** in OpenRGB to set each ARGB zone to its real LED count. This deployment used OpenRGB SDK `ResizeZone` (packet 1000, payload two u32 fields `zone_idx` and `new_size`) to set each of the three `Addressable RGB Header` zones to **100** LEDs. OpenRGB persisted this to `%APPDATA%\OpenRGB\Configuration.json`; after starting a new OpenRGB process the lengths were still 100/100/100. Then click **Refresh devices** in Lumen or wait for resync: the mainboard now reports **301 LEDs (1+100+100+100)**, and after `lumen off` wrote all of them black the user confirmed the case lighting turned off.
- **If reinstalling/resetting OpenRGB makes a zone report 0 LEDs again:** resize it in OpenRGB and let Lumen refresh/resync. **Lumen does not currently guess the real ARGB LED count, does not send ResizeZone, and has no separate strip-length configuration field.** 100 is the value configured in OpenRGB for this deployment; if a real strip/fan chain has more than 100 LEDs, increase it in OpenRGB (up to 500), then refresh Lumen.
- Lumen writes using the LED total newly reported by OpenRGB (no code change needed). If the LED count in the device list does not change after resizing, make sure OpenRGB saved its zone configuration and restart/reconnect it.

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

### Lumen exits by itself / schedules stop after about three days (Windows Task Scheduler 72-hour limit, fixed in v0.2.5)

- **Symptoms and evidence:** after about 72 hours of continuous running, Lumen “unexpectedly closed” and scheduled lighting stopped. The last `daemon.log` entry is typically a normal scheduled turn-on (for example 07:00 with 321 LEDs), with no off-log that evening, no “received exit command”, no panic, and no crash/WER record; `state.json` stops at the last successful action; the API port is unreachable and the process is gone, while the OpenRGB process Lumen launched may still be alive as an orphan.
- **Root cause:** Windows Task Scheduler tasks created by `schtasks /Create /SC ONLOGON /RL HIGHEST` carry a default `ExecutionTimeLimit=PT72H` (72 hours). After three days of continuous running, Task Scheduler terminates Lumen directly. Because this is not a Lumen-initiated exit, there is no graceful shutdown log; a supervised OpenRGB process is not automatically cleaned up when its parent is killed, so it can remain. Check `<ExecutionTimeLimit>` with `schtasks /Query /TN "Lumen Lighting Daemon" /XML`; Task Scheduler `LastTaskResult=267014` (`0x41306`) means the task was terminated, and task start time + 72 hours should fall between the last log and the next expected log.
- **Fix (v0.2.5 onward):** when installing/re-registering, the task XML is patched: `ExecutionTimeLimit` becomes `PT0S` (no run-duration limit), `<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>` is added (restart after 1 minute on failure, up to 3 times), and `StopIfGoingOnBatteries` / `DisallowStartIfOnBatteries` are set to false; `HIGHEST`, logon trigger, the original command line, and cleanup of old HKCU Run are preserved. `patch_task_xml` is an idempotent pure function covered by two unit tests.
- **What users of older versions should do:** in Settings → Autostart click **Disable autostart** and then **Enable autostart** (run Lumen as administrator to register the highest-privilege task; an ordinary process falls back to HKCU Run), or run `lumen.exe install` in an administrator terminal to re-register the task; then verify `ExecutionTimeLimit=PT0S` and `RestartOnFailure` in the task XML. If an OpenRGB process was left behind, end it manually in Task Manager (Lumen normally does not terminate supervised OpenRGB when exiting or uninstalling either).
- Note: `RestartOnFailure` is Task Scheduler retrying a failed task after 1 minute, at most 3 times; the v0.2.5 goal is to remove the hard 72-hour cap that caused “it always drops after three days”. If the task is ended manually or disabled by policy, it can still stop; check Task Scheduler history and `daemon.log`.

### Backend Failures, Retries, and Sync

- After a backend write failure (`backend.ok = false`), the scheduler retries **every 2 seconds** until it succeeds; recovery logs “connection to backend restored, lighting state synchronized”.
- **The 60-second periodic task is now a read-only health check and never rewrites lighting (v0.2.1 fix for “the whole case flashes every few minutes”).** When due, Lumen only calls `backend.discover()` to read the device list and confirm connectivity; it does **not** call `apply`, send `UpdateMode`, or write any LED. Success updates `devices` and `last_success`; `applied_spec` is cleared only when the controlled-device set/count/LED-count/scheme signature changes, so the next tick rewrites on demand. Failure sets `backend.ok=false`, logs “backend health check failed” once, clears `last_apply_attempt`, and the next tick immediately enters normal automatic retry; an `Unavailable` (connection) failure also triggers supervised OpenRGB launch.
- Hardware is now written only on real state changes: color/brightness/power, schedule arrival, manual commands, rule or device-scheme edits, takeover changes, Refresh devices (`/api/refresh`), and failure retry. Because periodic writes were removed, an external program changing lighting is no longer automatically overwritten every 60 seconds; click Refresh or trigger a state change when you want Lumen to re-apply.
- **No redundant mode switch when OpenRGB is already in the target mode:** during `apply`, if a controller's `active_mode` already equals the chosen controllable mode and that mode's `flags` lack the brightness bit (`MODE_FLAG_HAS_BRIGHTNESS = 0x10`; on this machine the USB ARGB mainboard and both RAM controllers use Direct with `0x20`), Lumen skips `UpdateMode` and only writes LED colors. Direct modes that do have the brightness bit (for example the discrete GPU with `flags=0x130`) still receive `UpdateMode` to raise device brightness to maximum first, after which Lumen scales it uniformly.
- **Fix scope:** the periodic rewrite and redundant mode switching that caused the flashing are fixed in code and unit tests (new test `already_active_direct_without_brightness_skips_redundant_mode_write`; Fake OpenRGB now defaults to `active_mode=0` so the initial switch path remains covered). Whether the user's actual case lighting is completely flicker-free still requires real-machine observation; this documentation does not claim “no longer flashes” as verified fact.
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
- `src/gui.rs`: eframe/egui native window and custom WinUI-style widgets across five pages (Overview; Schedule with rule editing and multi-select target picker; Devices with per-device takeover/schemes; Logs; Settings with the autostart switch and runtime environment; plus the custom-drawn HSV palette), system tray worker, rfd file dialog, background tasks, Windows enter-tray/restore/working-set trimming.
- `src/guictl.rs`: `GuiSignals` (one-shot `show`, sticky `quit`).
- `src/schedule.rs`: pure schedule engine with `targets` validation/matching, per-device filtered evaluation (`evaluate_for_device`, `device_auto_on`), and weekday normalization.
- `src/core.rs`: shared state machine (true-arrival `last_tick_at`, per-device targeted schedule frames, global manual-override matching, rule add/update/enable/delete, hot reload, per-device takeover/schemes, light backend rebuild vs. full switch, failure retries, a 60-second read-only `health_check` that never rewrites lighting, status/logs).
- `src/config.rs`: config model/validation (including `include_kinds` and `device_settings`), paths, atomic writes, wildcards, `effective_device` resolution.
- `src/backend/`: `openrgb.rs` (minimal OpenRGB SDK protocol v5 client: negotiates `min(server, 5)`, reads controllers/modes and `active_mode`, switches modes only when needed — skips `UpdateMode` when already in a brightness-less target Direct mode — and writes per-device LED colors), `openrgb_service.rs` (supervision and exponential backoff), `mock.rs` (demo backend: 24-LED mainboard + 48-LED fan controlled by default, optional 10-LED RAM stick), `mod.rs` (trait, types, category mapping, `apply_device_settings`, `device_led_color`).
- `src/server.rs`: loopback-only local API, Host/Origin/Sec-Fetch-Site guard, `spawn_gui_backend`, scheduler loop.
- `src/client.rs`: minimal local HTTP client for the CLI.
- `src/service.rs`: Windows scheduled task / HKCU Run value / Linux systemd user service; since v0.2.1 it reads the scheduled-task XML `RunLevel` to determine highest privilege, shared by the GUI Settings page and CLI `status`.
- `src/winutil.rs`: Windows std-handle inheritance handling and hiding the console window when running exclusively in it.

Test coverage and boundaries:

- **Unit tests (68 currently, all passing)**: schedule engine including `targets` matching and validation (device name / `vendor name` wildcards, max 64, trimming, case-insensitive duplicates, sorted save), per-device `evaluate_for_device` (no applicable rule defaults on, off wins same-minute ties) and `build_schedule` normalization; config (default chassis-only categories, `include`/`include_kinds`/`exclude` and per-device `enabled` override, `device_settings` validation and TOML round-trip); core state machine (true arrival and rule edits not clearing manual override; **targeted rule and edit tests**: a fan-only 22:30 Off turns off only that fan while the mainboard stays on; `update_schedule_at` renames/re-targets a rule and immediately updates per-device targets, persists config, rejects duplicate names and out-of-range indices; manual off on a mixed plan uniformly overrides all controlled devices; editing while manual keeps the override and does not re-light; Restore Auto resumes the per-device plan; plus per-device takeover/custom/keep-off persistence, backend rebuild without restarting OpenRGB, empty-file ignore, two-equal-hash hot reload); OpenRGB wire protocol (including the new v0.2.1 test `already_active_direct_without_brightness_skips_redundant_mode_write`: skip `UpdateMode` when `active_mode` is already a Direct mode without a brightness field, still send it when the mode has the brightness bit; Fake OpenRGB defaults to `active_mode=0` to cover the initial switch path); OpenRGB supervisor backoff; Mock backend (2 of 3 devices, 72 LEDs default, RAM custom scheme); local API request guard; autostart command line/status (including highest-privilege detection from task XML); HTTP client parsing; `GuiSignals`; Windows handle inheritance; v0.2.5 service task-XML tests `task_xml_removes_72h_limit_and_adds_restart_on_failure` and `task_xml_inserts_settings_when_execution_limit_is_missing` (PT72H→PT0S, add/keep RestartOnFailure 1 min × 3, battery flags false, insert limit into Settings when missing, idempotent); etc.
- **OpenRGB wire protocol**: tested automatically with a built-in **Fake OpenRGB server** (a test double listening on a real TCP socket; since v0.2.1 it defaults to `active_mode=0` so the initial switch to Direct remains covered) for frame format, protocol negotiation, controller/mode parsing (including `active_mode`), Direct selection, brightness handling, per-LED writes, black on off, errors when no Direct mode without partial writes, include/exclude selection, and unreachable-server errors. The new v0.2.1 test verifies that `apply` skips `UpdateMode` and only writes LEDs when the controller is already in the target brightness-less Direct mode, while still sending `UpdateMode` when the mode has a brightness field.
- **Integration tests (7 currently, `tests/e2e.rs`; all 7 pass on v0.2.5)**: Mock backend only, isolated temp directories under `target/test-tmp`, and random ports. The first six run a **headless `lumen daemon`** and cover health/status, on/off/auto/brightness/color with persistence, CLI schedule CRUD online/offline, config hot reload (valid, invalid, empty file, recovery), HTTP endpoints/validation (including `/api/gui/show` returning `409` in headless mode), and `stop` releasing the port. The seventh drives `spawn_gui_backend + GuiSignals + Mock Core` via the library API **without creating a window/tray**, validating the one-shot GUI-mode `/api/gui/show` signal, Host/Origin/Sec-Fetch-Site guard (including CLI and same-origin requests), and clean `/api/shutdown` exit without a GUI loop. **They never call `install`/`uninstall`, never open a native window, and never touch real hardware.**
- **Release build**: `cargo build --release` (Windows x64, wgpu/DX12) for **v0.2.5** produces 12,498,944 bytes, SHA-256 `e5934bb1bcf7801e7ff477fe7029d1cfe9927027a16cefd5ba2a469ee59a4039`; the binary was rebuilt with path sanitization (scanned: no local usernames, profile or project-drive paths, or personal hardware-model strings) and `dist/lumen.exe` has the same hash. All 68 unit tests and 7 e2e tests pass on v0.2.5.

### Verification Boundaries (Honest Scope)

- The OpenRGB wire protocol is covered by the Fake OpenRGB server and by real OpenRGB supervision and mainboard/GPU/RAM writes plus the case-ARGB zone fix in the current deployment; **other OpenRGB versions, other motherboards/cases/RAM modules, and more RGB hardware are not verified**.
- **Verified in the real v0.2.1 deployment (two RGB DDR5 memory modules):** OpenRGB 1.1 portable at `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe` runs under Lumen's supervision as `OpenRGB.exe --server` with administrator rights (no `--no-gui`). After installing PawnIO 2.2.0 and restarting OpenRGB, OpenRGB/Lumen enumerate **6 devices**: a mainboard, a discrete GPU, two `ENE DRAM` DIMMs (8 LEDs each), a keyboard, and a gamepad controller. The default six-category policy still controls only the mainboard. The GPU takeover was enabled by a real user click in the Devices page and survived a restart; `[[backend.device_settings]]` entries `key = "ENE DRAM"`, `enabled = true`, `mode = "inherit"` take over both same-named DIMMs. **v0.2.1 deployed runtime:** `version=0.2.1`, `on=true`, `mode=auto`, `in_sync=true`; about 12 seconds after startup it had discovered and selected **4/4 devices** (mainboard + discrete GPU + two ENE DRAM), **321 LEDs** total (mainboard 301 + GPU 4 + RAM 16), all `scheme=inherit`, current color `#B2E6F7`, brightness **100%** as set by the user; keyboard and gamepad were hot-plugged later and remain uncontrolled (6 enumerated in total, 4 selected). `lumen off` / `lumen auto` verified the real write path earlier. OpenRGB had reported all three ARGB header zones as 0 LEDs, so case ARGB received no writes; after OpenRGB `ResizeZone` set each to 100 (persisted in `%APPDATA%\OpenRGB\Configuration.json`, still 100/100/100 after a new OpenRGB process), the mainboard reported 301 LEDs and `lumen off` wrote all of them black; the user confirmed the case lighting turns off normally. A separate isolated headless test instance applied a custom `#FF8800 · 60%` scheme to the real mainboard (`in_sync=true`), then the main instance restored the global color; the current formal instance is `#B2E6F7` at 100%. On a formal instance (measured on v0.2.0), local API checks succeeded: `POST` added a rule targeted at `ENE DRAM` with correct `targets` / `targets_label`; `PUT` edited an existing rule (rename/time/weekdays/enabled/multiple targets); `DELETE` removed the test rule, leaving the original two rules and `in_sync=true`. **Flicker fix:** the code and unit test for read-only periodic health checks and skipping redundant `UpdateMode` are fixed and deployed in v0.2.1; whether the user-perceived flashing is completely eliminated still awaits real-machine confirmation and is not recorded as verified “no longer flashes”. **Not yet verified:** other RAM brands/models, keyboard/controller takeover writes, a custom scheme on the real GPU, real mouse clicks on the Settings page autostart buttons, other OpenRGB versions/hardware; broader per-control mouse clicks have not been automated by us (palette, rule editing, multi-select, and Settings layout were verified by native-ui in an isolated Mock instance).
- **Windows Scheduled Task / Linux systemd:** automated tests never call `install`/`uninstall`. The formally installed task is `Lumen Lighting Daemon` (`State=Ready`, `Principal.RunLevel=Highest`, action `lumen.exe --config ... gui --minimized`), and HKCU Run has no `Lumen` value (the old value was removed automatically). On the actually deployed v0.2.1, the autostart line of `lumen status` read `Windows 计划任务（登录时触发） · 已安装，使用最高权限运行` (Windows scheduled task at logon · installed, running with highest privileges), proving the v0.2.1 fix that reads `<RunLevel>HighestAvailable</RunLevel>` from the task XML; the Settings page shows highest privilege. v0.2.5 adds two `patch_task_xml` unit tests and the `apply_task_limits` flow (export XML → patch → UTF-16LE+BOM temp file → `schtasks /Create /XML` re-register → remove temp file); **existing-task real-machine verification:** The v0.2.5 installed build ran `lumen install --no-start` (UAC-elevated re-registration; the existing `config.toml` had the same hash before and after and was not rewritten). The re-registered task `Lumen Lighting Daemon` measured: `ExecutionTimeLimit=PT0S`, `RestartCount=3`, `RestartInterval=PT1M`, `StopIfGoingOnBatteries=False`, `DisallowStartIfOnBatteries=False`, `MultipleInstances=IgnoreNew`, `RunLevel=Highest`, `State=Running`. After old orphan OpenRGB processes were cleaned up, the task was formally started with `Start-ScheduledTask`: both Lumen v0.2.5 and its supervised OpenRGB child ran, `LastTaskResult=267009` (`0x41301`, running); startup caught up the missed 07:00 turn-on schedule; API status reported `version=0.2.5`, `on=true`, `mode=auto`, `in_sync=true`, `selected=4/4`, `leds=321`, `color=#B2E6F7`, `brightness=100`.. **An actual autostart run after logoff/logon has still not been tested.** The HKCU Run fallback was smoke-tested on a `%LOCALAPPDATA%` copy. The Linux systemd user service is unverified.
- **Native GUI / tray verified facts:** the window starts; the existing `docs/screenshot-native.png` is kept as the real-backend illustration (dark theme, OpenRGB SDK connected, mainboard-only default; it shows the previous four-page navigation and is not a screenshot of the temporary v0.1.0-text build). Layout, Chinese fonts, and the five pages render. **v0.2.4 tray-ghost elimination and cached-window-handle fix (isolated Mock debug verification):** normal `gui` start → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` (clicking X) → `alive=True iconic=True visible=False ex=0x190 rect=237×39` (hidden, no desktop ghost), WS≈3 MB, CPU≈0 s/3 s → `lumen open` restores `iconic=False visible=True ex=0x40110 rect=1642×1136` normally → `WM_CLOSE` again returns to `iconic=True visible=False ex=0x190` → `lumen stop` exits the process (`alive=False`). `gui --minimized` start runs the same `enter_tray` (tool window → minimize → hide): `ex=0x190`, iconic, `visible=False`, WS≈3 MB; after `open`, `ex=0x40110` displays normally; closing again returns to `iconic=True visible=False ex=0x190`; after `stop`, the process exits. The title-bar “—” button is an ordinary system minimize to the taskbar (taskbar button and Alt+Tab kept), distinct from X close-to-tray. The worker operates native windows through the first-frame cached HWND (`raw-window-handle` 0.6), no longer enumerating minimized windows; actual mouse clicks and post-reboot user experience still await real-machine confirmation. Periodic repaint (~250 ms) is paused while minimized/in tray, and the working set is trimmed about 120 ms after close-to-tray. `/api/gui/show`, `lumen open`, and `/api/shutdown` from the hidden tray state exiting cleanly and releasing the port were verified; CLI color/brightness, power, Restore Auto, and add-schedule commands during a GUI run all hit the same Core and appear in logs. **UI added in v0.2.0 (carried into v0.2.4):** the HSV palette, rule editing, multi-select target picker, and preservation of offline/unknown targets are implemented in the final `src/gui.rs`; the native-ui teammate verified their layout/interactions in an **isolated Mock instance** (temporary screenshots from that build show v0.1.0 text and are not used as official screenshots here). The real GUI user confirmed **ARGB turning off works normally** after the zone fix. **Settings page added in v0.2.1:** the fifth navigation item **Settings** (gear icon) contains the **Autostart** and **Runtime environment** cards; its layout and both enabled/disabled styles were verified by native-ui in an isolated Mock instance (temporary screenshots such as `target/gui-settings-nu-1.png` are not used as official release screenshots). **Real mouse clicks on the Settings page Enable autostart / Disable autostart buttons have not been tested**; the underlying service install/uninstall and CLI were smoke-tested earlier, and v0.2.1 real-machine `lumen status` confirmed the highest-privilege display; the Settings page will show highest privilege. Our earlier automated CUA authorization timed out, so individual mouse clicks on the new Devices controls and the tray menu/icon and rfd dialog were not all verified (v0.2.4 close/restore/exit flows were debug-verified in an isolated Mock via `WM_CLOSE`/`lumen open`/`lumen stop`). The GUI has no automated pixel/screenshot regression tests and integration tests create no windows.
- **Devices page / interaction boundary:** device cards, Takeover toggle, three scheme segments, custom color/brightness editor, and Apply/Cancel layout were rendered in an isolated Mock instance (`docs/screenshot-devices.png` is an illustration with demo/test data). Under real OpenRGB, the Core/config/apply path for per-device takeover and schemes is covered by the 68 unit tests, the real mainboard custom-scheme test above, and the real discrete GPU takeover enabled through the GUI and persisted across restart. Our own earlier automated CUA authorization timed out, so we did not individually click every Devices/Tray control; tray menu/icon clicks and the rfd file dialog were likewise not individually mouse-tested, while the close-to-tray flow was tested via `CloseMainWindow`/`WM_CLOSE`. The GUI has no automated pixel/screenshot regression tests and integration tests create no windows.
- **Performance** figures are from the environment in [Performance and Resource Usage](#performance-and-resource-usage); different GPUs/drivers/Windows versions can differ. Working Set is not private commit.
- **Development-environment note:** under restrictive policies, unsigned native programs built under a restricted source directory may be denied `%APPDATA%`/registry writes; running a copy from `%LOCALAPPDATA%\Programs\Lumen` works and is also why tests use `target/test-tmp`.

## Known Limitations and License

- Each controlled device supports only a **single static color** (inherit global, its own custom color/brightness, or keep-off while globally on), plus software brightness and targeted scheduled/manual on/off. Hardware effects, music sync, multi-zone gradients, per-LED patterns, and multiple colors inside one device are **not supported**. Palette dragging is preview-only; you must click Apply / Apply scheme. Rule `targets` match by name/wildcard, cannot distinguish same-named devices (two `ENE DRAM` DIMMs act together), and cannot target an OpenRGB controller index.
- “Off” writes black; it does not cut motherboard 5V ARGB power or PSU power. Standby power, firmware behavior, and vendor-software takeover are outside Lumen's control. **ARGB LED-count boundary:** Lumen writes only LEDs OpenRGB reports; if an ARGB header reports 0 LEDs, resize the zone in OpenRGB (100 each here, maximum 500). Lumen does not guess ARGB lengths, send ResizeZone, or expose a separate strip-length config field; an OpenRGB reset may require resizing again.
- **RAM lighting (such as ENE DRAM)** depends on OpenRGB support, administrator rights, and third-party PawnIO. Only this machine's two RGB DDR5 DIMMs are verified; other brands/models are not guaranteed. PawnIO is not bundled or auto-installed by Lumen; install/uninstall it from its official source.
- Uses system local time with no dedicated timezone/DST handling; a wrong system clock directly affects schedules.
- No OS sleep/wake notification integration; the scheduler polls every 300 ms, does not run while asleep, and catches up once to the most recent trigger after wake/startup.
- Only OpenRGB and Mock backends are built in. Lumen does not directly touch USB/SMBus/EC or vendor SDKs. OpenRGB must support the device, and the device needs a Direct or per-LED-flag mode; otherwise exclude or disable it.
- `manage_server` works only for local OpenRGB. Remote SDK servers must be kept running manually. Lumen does not install OpenRGB or its drivers.
- Exiting/uninstalling Lumen does not terminate supervised OpenRGB, which may keep running; terminate it manually if desired. Backend switches/hot reload of connection fields terminate only the OpenRGB child that the current supervisor owns.
- The native window/tray path is Windows-first. On Linux/macOS, tray and show behavior partly relies on egui viewport commands, and the Win32 enter-tray/restore/working-set helpers are no-ops; they were not validated equivalently to Windows, and the performance optimizations were not measured there. Missing CJK fonts can render Chinese as boxes.
- The UI supports adding, editing, enabling/disabling, and deleting rules, plus a Settings page for autostart (highest-privilege task preference with HKCU Run fallback) and runtime environment/version information; it still has no rule reordering, no targeting by controller index, and no separate minimize/theme persistence settings page; manual light/dark theme selection lasts only for the current run.
- Version `0.2.5`, **MIT License** (see [LICENSE](LICENSE)). Verified scope covers v0.2.5 unit/e2e tests and the real v0.2.1 deployment described above (version 0.2.1, selected 4/4 at about 12 s, 321 LEDs, `#B2E6F7` at 100%, `in_sync=true`), the automatic-review/highest-privilege CLI status display, and Settings page layout in an isolated Mock instance. **v0.2.4 fixes the tray close behavior and ghost title bar:** the upper-right X tucks Lumen into the system tray notification-area hidden-icon panel via `WS_EX_TOOLWINDOW` + `SW_MINIMIZE` → `SW_HIDE` (no taskbar button, no Alt+Tab entry, no 237×39 title-bar ghost at the desktop's lower-left corner); the title-bar “—” button is an ordinary minimize to the taskbar; the v0.2.2 cached-HWND root-cause fix is retained. Close → tray (`visible=False`, `iconic=True`, `ex=0x190`, WS≈3 MB, CPU 0 s/3 s) → `lumen open` restore (`visible=True`, `ex=0x40110`, rect=1642×1136) → close again → `lumen stop` exit (`alive=False`) was debug-verified in an isolated Mock; actual mouse clicks and post-reboot user experience await real-machine confirmation. **v0.2.5 fixes the Windows Task Scheduler 72-hour run limit:** newly registered tasks use `ExecutionTimeLimit=PT0S`, `RestartOnFailure` (1 minute × 3), and battery stop/start flags off, preventing the task from being killed after three days of continuous running (old tasks must be re-registered; see [autostart troubleshooting](#lumen-exits-by-itself--schedules-stop-after-about-three-days-windows-task-scheduler-72-hour-limit-fixed-in-v025)); existing-task verification is under [Development and Testing](#development-and-testing). The flicker fix is deployed but actual visual flicker still awaits user confirmation. **Unverified:** real mouse clicks on the Settings page autostart buttons, other boards/devices/RAM modules, a custom scheme on the real GPU, keyboard/controller writes, broader per-control mouse interaction by our own automation, a logoff/logon autostart trigger, and Linux systemd. Confirm targeted rules, device schemes, and palette behavior in demo mode first, then validate on your target machine.

