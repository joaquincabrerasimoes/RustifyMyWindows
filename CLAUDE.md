# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Layout

**Rustify My Windows** is a single git repository (mono repo): the apps live under `apps/`, each its own Cargo package (no workspace), plus the installer crate:

- `apps/rusty-explorer/`: **Rusty Explorer** (`rusty-explorer.exe`, formerly BetterShell), a replacement for `explorer.exe`: taskbar, tray, start menu, notifications, desktop, snapping, screenshots/recording, Quick Settings, sound mixer, file manager, context menu, Control Panel.
- `apps/rusty-taskmanager/`: **Rusty Task Manager** (`rusty-taskmanager.exe`, formerly TaskMaster), a replacement for Task Manager and Resource Monitor.
- `installer/`: **Rustify My Windows** (`rustify-my-windows.exe`), installs/updates/removes the apps, with a System Restore point before each change.
- `plugins/`: Rusty Explorer's official plugins, each its own Cargo project (`onedrive` DLL, `google-drive`, `google-calendar`, `microsoft-calendar` exes), plus `plugins/sdk/` (source included by `#[path]`, not a crate). `shared/` holds `json.rs` and `http.rs`, included by the installer, Rusty Explorer and the plugins.

Run cargo commands from inside the project folder. Each README holds the full feature list and command-line flags. `.\build.ps1` builds all apps, then the plugins, then the installer (`-Test` runs every test suite).

Versions: each project's `Cargo.toml` `version` is its release version (Rusty Explorer `0.3.0-alpha`, Rusty Task Manager `0.5.0-beta`, the installer `0.6.0-beta`); a plugin's is `version=` in its `plugin.ini` (released as `plugin-<id>-v<version>`). `.github/workflows/build.yml` builds and tests on every push/PR; on `main`, `.github/scripts/release.sh` publishes a GitHub release `<id>-v<version>` for every project whose version has none yet, and the installer's auto-update (`installer/src/update.rs`) reads those releases. Bump the version to ship.

## Commits

- **Never add Claude (or any AI) as a co-author or collaborator.** No `Co-Authored-By: Claude ...` trailers, no `Claude-Session:` lines, no "Generated with Claude Code" lines in commit messages or pull request descriptions. This overrides any default attribution instructions.
- Commit as the repository owner's configured git identity only.

## Rules shared by all projects

- **No crates at all.** `[dependencies]` is empty on purpose, and so is `[build-dependencies]`. Every Win32, COM, WinRT, NT, PDH, ETW, DXGI and GDI+ binding is hand-declared in-tree. Add a binding next to the existing ones; don't add the `windows`/`winapi` crates.
- Windows-only, MSVC toolchain. `build.rs` embeds `app.manifest` through MSVC linker args (Per-Monitor-V2 DPI, ComCtl v6, long paths). Rusty Task Manager's and the installer's `build.rs` also rasterise the app icon into a `.res` file, without `rc.exe`.
- The UI is drawn by hand with GDI/GDI+ into back buffers. There is no GUI framework. DLLs that may be missing (Voicemeeter, NVML) load at runtime and are never required.
- Release profile: fat LTO, `codegen-units = 1`, stripped. Release builds are slow, and tests are normally run in release.

## Rusty Explorer (`apps/rusty-explorer/`)

```
cargo build --release
cargo test --release                              # transfer engine, config, capture tests
cargo test --release <name>                       # one test (substring filter)
cargo test --release -- --ignored --nocapture bench_   # benchmarks (bench_copy needs BS_BENCH_SRC / BS_BENCH_DST)
```
`BS_FTP_URL=ftp://user:pass@host:port/` turns on the FTP round-trip test. Several ignored tests read env vars (`BS_CONFIG_DIR`, `BS_SHARE`, `BS_RECORD_FILE`/`BS_RECORD_SECS`). See `src/tests.rs` and `src/capture/tests.rs`.

When Rusty Explorer is running as the session shell from `target/release`, the exe is locked. `/target-dev` is gitignored, which suggests the alternative: build with `--target-dir target-dev`. To try shell UI without replacing Explorer, use `rusty-explorer.exe --shell-test`. To try a file-manager-only window, use `--explorer --standalone`. Single-component dev modes are `--mixer-test`, `--record-test`, `--audio-probe` and `--startup-plan`. Logs are in `%LOCALAPPDATA%\RustyExplorer\logs` (one per process; `src/logging.rs`: `error!`..`trace!` macros, panic/crash/hang reports with symbolized stacks from `rusty_explorer.pdb`, minidumps). `config::get()` panics instead of deadlocking when re-entered on the same thread: never hold its guard across another `get()`. Config is `%APPDATA%\RustyExplorer\config.ini`, which `BS_CONFIG_DIR` overrides.

Architecture:
- **One exe, several process roles**, chosen in `src/main.rs`: shell (`shell::run`), file manager only, settings, and the standalone tools. Each process creates a hidden message-only IPC window whose title names its role (`"Rusty Explorer Shell"`, `"Rusty Explorer Files"`, ...). A new invocation first calls `forward_to_running`, which sends its args through `WM_COPYDATA` to an existing process. The file-manager-only process quits on a timer once no windows, transfers or settings are open.
- **Bindings**: `src/sys.rs` holds the shared Win32 types and externs. Module-specific externs stay in their own module (`#[link(name = ...)]` blocks in `fm.rs`, `snap.rs`, `ctxmenu.rs`, ...).
- **Window pattern**: implement `util::Wnd` (`handle(...) -> Option<LRESULT>`, `None` = `DefWindowProc`), then `register_class::<T>` + `create_window(state, ...)`. The trampoline in `src/util.rs` owns the boxed state (freed on `WM_NCDESTROY`) and catches panics in handlers.
- **Cross-window messaging**: `src/app.rs` keeps a registry of top-level windows and `WM_APP_*` messages (`WM_APP_CONFIG`, `WM_APP_LOC_CHANGED`, ...). `app::broadcast` / `app::location_changed` fan them out. Data passes between threads as `util::post_box` (a boxed value in `lParam`, which the receiver must take back).
- **Config**: `config::get()` / `snapshot()` / `update(...)` over a hand-written INI dialect. Changes made by another process arrive as `WM_APP_CONFIG_RELOAD`. FTP passwords are DPAPI-encrypted. The right-click menu is stored apart, in `contextmenu.ini`.
- **Threads**: anything that blocks runs off the UI thread. `vfs.rs` listings (local, network, FTP, Recycle Bin, search), `thumbs.rs`, the `transfer.rs` worker pool, and `quick/worker.rs`, an MTA thread for WinRT, media, radios, Wi-Fi, Bluetooth and DDC that posts `WM_QS_UPDATE`.
- **Locations**: `vfs::Loc` (`Local`, `ThisPc`, `Network`, `Recycle`, `Server`, FTP, ...) is the common address type for the file manager, sidebar, transfers and the args parser.
- **Open / Save As dialogs**: `filedialog/` is a separate cdylib crate (no crates either), built by `build.ps1` for `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc` before the exe, which embeds both DLLs when `build.rs` finds them (cfg `re_fd64`/`re_fd32`). `src/filedialog.rs` registers them per user (HKCU CLSID of the two dialog classes); the DLL wraps the real dialog and runs `--pick` (`src/fm/pick.rs`, the file manager window with a bottom panel). They talk through `filedialog/src/proto.rs` (also compiled into the exe as `fdproto`). `src/dlgtake.rs` (shell only) drives Windows dialogs the DLL never sees (Office/App-V, GetOpenFileName apps). Test with `--file-dialogs on` + any app's Save As, and `--dialog-test`; registering changes every app's dialogs for the user, so turn it back `off` after testing with a dev build.
- Subsystems with their own folders: `audio/` (Core Audio, per-app policy config, Voicemeeter Remote API), `capture/` (snip overlay, Media Foundation MP4), `cpanel/` (Control Panel namespace and native pages), `quick/` (Quick Settings), `plugins/` (plugin engine).
- **Plugins** (`src/plugins/`, developer guide in `docs/plugins.md`): JSON-RPC 2.0 over two transports in `host.rs` (exe: JSON lines on stdin/stdout, started with `--rusty-plugin`; dll: `rusty_plugin_open/message/close` exports). `manifest.rs` reads `plugin.ini`; `mod.rs` finds plugins (`<exe dir>\plugins`, `%LOCALAPPDATA%\RustyExplorer\plugins`, `RE_PLUGINS_DIR`), starts them on first use per process, and answers their requests (log, status, notify, secrets, settings, open_url, refresh -> `WM_APP_PLUGINS`); `safe.rs` records crashes in `crashes.txt` (a DLL crash turns that plugin off, 3 in a row = safe mode, DLLs off); `catalog.rs` installs `plugin-<id>-v<ver>` GitHub releases; `window.rs` is Settings > Plugins. Calls into plugins block, so only from worker threads.
- **Calendar** (`src/calendar.rs`): events in `%APPDATA%\RustyExplorer\calendar.txt` (local + plugin calendars), sync with calendar plugins every 10 min (push pending changes, then pull with the plugin's sync token), reminders, the event editor; the day panel is in `flyouts.rs`.
- Plugin crates: `cargo build --release` / `cargo test --release` in `plugins/<id>`. Exe plugins can be tried by piping JSON lines to `<exe> --rusty-plugin`. The calendar plugins' built-in OAuth client IDs (`CLIENT_ID` consts) are empty until registered; users can set their own in the plugin settings.

## Rusty Task Manager (`apps/rusty-taskmanager/`)

```
cargo build --release
cargo test --release            # unit tests live inline in sys/gpu.rs, sys/virt.rs, sys/install.rs, ui/perf.rs, ui/table.rs
cargo test --release <name>
target\release\rusty-taskmanager.exe --screenshot out.png --page 1 --theme dark --size 1200x800
```
`--screenshot` renders off-screen after a few samples, writes a PNG and exits. Use it to check UI changes visually. Pages: 0 Processes, 1 Performance, 2 GPU, 3 Virtualization, 4 App history, 5 Startup, 6 Users, 7 Details, 8 Services, 9 Resource Monitor, 10 Settings. Panics go to `%APPDATA%\RustyTaskManager\crash.log` (`panic = "abort"` in both profiles). Features that need elevation (protected processes, all handles, ETW kernel trace, HCS) degrade when it runs unelevated.

Architecture:
- `src/ffi.rs` declares every API with `#[link(..., kind = "raw-dylib")]`, so no import libraries are needed. Keep new externs there.
- `src/sampler.rs`: a background thread builds an immutable `Snapshot` each interval and posts `WM_APP_SNAPSHOT`. The UI swaps in the `Arc<Snapshot>` and only paints it; the UI thread never collects data.
- `src/sys/`: the data sources the sampler calls (processes, system, hardware/PDH, services/sessions, ETW, GPU via D3DKMT + runtime-loaded NVML + introspection, VMs/WSL/containers in `virt.rs`, the IFEO default-task-manager install in `install.rs`).
- `src/ui/`: `app.rs` (window shell, input, menus), `gfx.rs`/`theme.rs` (drawing, presets), `table.rs` (the virtualized table used by most pages), one file per page.
- Settings are in `%APPDATA%\RustyTaskManager\settings.ini` (`src/settings.rs`).

## Installer (`installer/`)

```
cargo build --release      # embeds ../apps/<id>/target/release/<exe>; build the apps first (build.ps1 does)
cargo test --release
target\release\rustify-my-windows.exe --list
```
- `src/apps.rs` is the single list of apps: `build.rs` and `src/catalog.rs` both `include!` it. Adding an app = a Cargo project under `apps/` + an entry there (+ the workflow's file list and `release.sh`). `warning` marks an unstable app: shown on its card and confirmed before the first install.
- `src/update.rs` (+ `http.rs` WinHTTP, `json.rs`): GitHub releases check, semver with pre-releases, download to `%LOCALAPPDATA%\RustifyMyWindows\updates`, then the normal elevated step with `payload=<dir>` (a newer downloaded installer runs it, replacing the Program Files copy). Installed copies run `--update-notify` at sign-in (HKLM Run value `RustifyMyWindowsUpdates`).
- `src/ops.rs`: a change runs in three phases: per-user uninstall steps (unelevated), then one elevated run of the same exe (`--apply install=.. remove=.. rp=.. rollback=.. log=<file>`: restore point, files in `%ProgramFiles%\Rustify My Windows\<App>\`, admin steps, shortcuts, Apps & features entry, `state.ini`), then per-user install steps. The elevated side reports through the log file; its last `ERROR: ` line is the failure.
- `src/restore.rs`: `SRSetRestorePointW` (srclient), lifting the one-per-day throttle for the call; rollback uses Windows PowerShell's `Restore-Computer`.
- `src/ui.rs`: GDI window, follows the Windows light/dark app mode. `src/ffi.rs` holds every extern (raw-dylib).
- Installing for real changes the shell and Task Manager redirect of the machine: don't run `--install`/`--apply` to test unless asked.