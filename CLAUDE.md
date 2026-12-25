# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Layout

**Rustify My Windows** is a single git repository (mono repo): the apps live under `apps/`, each its own Cargo package (no workspace), plus the installer crate. App folders carry the display name (with spaces: quote the paths); ids like `rusty-explorer` stay the crate, exe, release tag and installer state names, which installed copies depend on:

- `apps/Rusty Explorer/`: **Rusty Explorer** (`rusty-explorer.exe`, formerly BetterShell), a replacement for `explorer.exe`: taskbar, tray, start menu, notifications, desktop, snapping, screenshots/recording, Quick Settings, sound mixer, file manager, context menu, Control Panel.
- `apps/Rusty Task Manager/`: **Rusty Task Manager** (`rusty-taskmanager.exe`, formerly TaskMaster), a replacement for Task Manager and Resource Monitor.
- `apps/Rusty Calculator/`, `apps/Rusty Camera/` and `apps/Rusty Photos/`: small apps (`rusty-calculator.exe`, `rusty-camera.exe`, `rusty-photos.exe`) that share a window layer.
- `apps/Rusty Paint/`: **Rusty Paint** (`rusty-paint.exe`), a replacement for Paint with layers and transparency, on the same window layer.
- `installer/`: **Rustify My Windows** (`rustify-my-windows.exe`), installs/updates/removes the apps, with a System Restore point before each change.
- `plugins/`: Rusty Explorer's official plugins, each its own Cargo project (`onedrive` DLL, `onedrive-sync`, `google-drive`, `google-calendar`, `microsoft-calendar` exes), plus `plugins/sdk/` (source included by `#[path]`, not a crate). `shared/` holds `json.rs` and `http.rs`, included by the installer, Rusty Explorer and the plugins, `icons.rs` (every icon, for the build scripts), and `gui.rs` and `build_app.rs` for the small apps.

Run cargo commands from inside the project folder. Each README holds the full feature list and command-line flags. `.\build.ps1` builds all apps, then the plugins, then the installer (`-Test` runs every test suite).

Versions: each project's `Cargo.toml` `version` is its release version; a plugin's is `version=` in its `plugin.ini` (released as `plugin-<id>-v<version>`), with its `Cargo.toml` kept equal. `.github/workflows/build.yml` builds and tests on every push/PR; on `main`, `.github/scripts/release.sh` publishes a GitHub release `<id>-v<version>` for every project whose version has none yet, and the installer's auto-update (`installer/src/update.rs`) reads those releases. To ship, bump the version, its `Cargo.lock` and the table in the root `README.md`. The installer embeds the apps and plugins, so bump it too when its bundled copies should change. A change in `shared/` or `plugins/sdk/` only ships with a version bump of each project that includes it. Release notes are the subjects of the commits that touched the project's folder since its last release, so write them for users.

## Commits

- **Never add Claude (or any AI) as a co-author or collaborator.** No `Co-Authored-By: Claude ...` trailers, no `Claude-Session:` lines, no "Generated with Claude Code" lines in commit messages or pull request descriptions. This overrides any default attribution instructions.
- Commit as the repository owner's configured git identity only.

## Rules shared by all projects

- **No crates at all.** `[dependencies]` is empty on purpose, and so is `[build-dependencies]`. Every Win32, COM, WinRT, NT, PDH, ETW, DXGI and GDI+ binding is hand-declared in-tree. Add a binding next to the existing ones; don't add the `windows`/`winapi` crates.
- Everything must start on a clean or stripped-down Windows (tiny11): `.cargo/config.toml` links the C runtime statically (`build.ps1` checks for `VCRUNTIME140`), and DLLs of optional Windows features are delay-loaded in `build.rs` (`/DELAYLOAD`) with a `LoadLibraryW` check before the first call.
- Windows-only, MSVC toolchain. Each app's and the installer's `build.rs` embeds a manifest through MSVC linker args (Per-Monitor-V2 DPI, ComCtl v6; `app.manifest` in Rusty Explorer, a string in `build.rs` in the others) and draws the icons into a `.res` file, without `rc.exe`: `shared/icons.rs` draws all of them (forged iron plates with a lit symbol; the installer is the logo), with separate drawings for 16 and 32 pixels.
- The UI is drawn by hand with GDI/GDI+ into back buffers. There is no GUI framework. DLLs that may be missing (Voicemeeter, NVML) load at runtime and are never required.
- Release profile: fat LTO, `codegen-units = 1`. Release builds are slow, and tests are normally run in release. Rusty Explorer isn't stripped: its `.pdb` (line tables) symbolizes the crash logs.
- Panics: Rusty Explorer and the plugins must unwind (panics are caught at the window procedure and in `plugins/sdk/rpc.rs`); Rusty Task Manager and the installer use `panic = "abort"`.

## Rusty Explorer (`apps/Rusty Explorer/`)

```
cargo build --release
cargo test --release                              # transfer engine, config, capture tests
cargo test --release <name>                       # one test (substring filter)
cargo test --release -- --ignored --nocapture bench_   # benchmarks (bench_copy needs BS_BENCH_SRC / BS_BENCH_DST)
```
A plain `cargo build` without the `filedialog/` DLLs built first only warns, and gives an exe without the Open / Save As dialogs (`build.ps1` builds them).

`BS_FTP_URL=ftp://user:pass@host:port/` turns on the FTP round-trip test. Several ignored tests read env vars (`BS_CONFIG_DIR`, `BS_SHARE`, `BS_RECORD_FILE`/`BS_RECORD_SECS`). See `src/tests.rs` and `src/capture/tests.rs`.

When Rusty Explorer is running as the session shell from `target/release`, the exe is locked. `/target-dev` is gitignored, which suggests the alternative: build with `--target-dir target-dev`. To try shell UI without replacing Explorer, use `rusty-explorer.exe --shell-test`. To try a file-manager-only window, use `--explorer --standalone`. Single-component dev modes are `--mixer-test`, `--record-test`, `--audio-probe` and `--startup-plan`. Logs are in `%LOCALAPPDATA%\RustyExplorer\logs` (one per process; `src/logging.rs`: `error!`..`trace!` macros, panic/crash/hang reports with symbolized stacks from `rusty_explorer.pdb`, minidumps); `RE_LOG=error|warn|info|debug|trace` sets the level. `config::get()` panics instead of deadlocking when re-entered on the same thread: never hold its guard across another `get()`. Config is `%APPDATA%\RustyExplorer\config.ini`, which `BS_CONFIG_DIR` overrides.

Architecture:
- **One exe, several process roles**, chosen in `src/main.rs`: shell (`shell::run`), file manager only, settings, and the standalone tools. Each process creates a hidden message-only IPC window whose title names its role (`"Rusty Explorer Shell"`, `"Rusty Explorer Files"`, ...). A new invocation first calls `forward_to_running`, which sends its args through `WM_COPYDATA` to an existing process. The file-manager-only process quits on a timer once no windows, transfers or settings are open.
- **Windows' own apps** (`src/apphost.rs`): Settings, the Store and other packaged apps only finish starting when `ShellAppRuntime.exe` (Windows 11) or explorer.exe holds the shell window, so `shell::run` starts it before the desktop window, hides its window, marks the session's startup programs as run (it would run them again) and ends it before giving way to explorer.exe. `GetShellWindow()` is therefore its window, not ours: use `desktop::hwnd()`. The host also brings Microsoft's Start, which opens on a lone Win press: `ll_keyboard` in `shell.rs` masks the Win key's release and takes Ctrl+Esc.
- **Bindings**: `src/sys.rs` holds the shared Win32 types and externs. Module-specific externs stay in their own module (`#[link(name = ...)]` blocks in `fm.rs`, `snap.rs`, `ctxmenu.rs`, ...).
- **Guardian** (`src/guard.rs`): the shell starts a second process, `--guard <pid>`, which starts it again (`--session --after-crash`) after a crash or a 40 s hang, and Windows Explorer after 5 crashes in a row. Exit codes 0 and 1 (End task) mean it was ended on purpose: end a shell with one of them when it must stay closed.
- **Window pattern**: implement `util::Wnd` (`handle(...) -> Option<LRESULT>`, `None` = `DefWindowProc`), then `register_class::<T>` + `create_window(state, ...)`. The trampoline in `src/util.rs` owns the boxed state (freed on `WM_NCDESTROY`) and catches panics in handlers.
- **Cross-window messaging**: `src/app.rs` keeps a registry of top-level windows and `WM_APP_*` messages (`WM_APP_CONFIG`, `WM_APP_LOC_CHANGED`, ...). `app::broadcast` / `app::location_changed` fan them out. Data passes between threads as `util::post_box` (a boxed value in `lParam`, which the receiver must take back).
- **Config**: `config::get()` / `snapshot()` / `update(...)` over a hand-written INI dialect. Changes made by another process arrive as `WM_APP_CONFIG_RELOAD`. FTP passwords are DPAPI-encrypted. The right-click menu is stored apart, in `contextmenu.ini`.
- **Threads**: anything that blocks runs off the UI thread. `vfs.rs` listings (local, network, FTP, Recycle Bin, search), `thumbs.rs`, the `transfer.rs` worker pool, and `quick/worker.rs`, an MTA thread for WinRT, media, radios, Wi-Fi, Bluetooth and DDC that posts `WM_QS_UPDATE`.
- **Thumbnails** (`src/thumbs.rs`): made in the helper process `--thumb-host` (`thumbs/host.rs`, both ends of the pipe), because codecs and other programs' handlers may crash; a request that ends it is tried once more alone, then keeps its icon. `thumbs/make.rs` reads pictures (WIC), PDFs (`Windows.Data.Pdf`) and videos (Media Foundation, on the GPU when there is one); whatever it returns `None` for goes to the installed handlers. Finished ones are kept in `%LOCALAPPDATA%\RustyExplorer\thumbs` (`RE_THUMBS_DIR` overrides). A helper that talks over stdin/stdout must take the two handles away from the rest of the process (`own`), or a DLL that looks at them while loading hangs. `--thumb-shot <folder> <out.png> [size] [old]` draws a folder's thumbnails on a sheet and prints the times: look at the sheet, a wrong picture has the right size.
- **Locations**: `vfs::Loc` (`Local`, `ThisPc`, `Network`, `Recycle`, `Server`, FTP, ...) is the common address type for the file manager, sidebar, transfers and the args parser.
- **Open / Save As dialogs**: `filedialog/` is a separate cdylib crate (no crates either), built by `build.ps1` for `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc` before the exe, which embeds both DLLs when `build.rs` finds them (cfg `re_fd64`/`re_fd32`). `src/filedialog.rs` registers them per user (HKCU CLSID of the two dialog classes); the DLL wraps the real dialog and runs `--pick` (`src/fm/pick.rs`, the file manager window with a bottom panel). They talk through `filedialog/src/proto.rs` (also compiled into the exe as `fdproto`). `src/dlgtake.rs` (shell only) drives Windows dialogs the DLL never sees (Office/App-V, GetOpenFileName apps). Test with `--file-dialogs on` + any app's Save As, and `--dialog-test`; registering changes every app's dialogs for the user, so turn it back `off` after testing with a dev build.
- Subsystems with their own folders: `audio/` (Core Audio, per-app policy config, Voicemeeter Remote API), `capture/` (snip overlay, Media Foundation MP4, and Rusty Snipping Tool: `editor.rs` is its window, a process of its own per window (`--snip-editor [file]`), `ink.rs` the strokes, crop and undo without UI, `ocr.rs` and `share.rs` WinRT; `--snip-shot <folder>` draws it to PNGs), `cpanel/` (Control Panel namespace and native pages), `quick/` (the panels of the network, quick settings and battery icons, one `Entry` each; the volume icon's is the mixer; `--quick-shot <folder>` draws them to PNGs, `RE_FAKE_BATTERY=<percent>` pretends there is a battery), `plugins/` (plugin engine).
- **Plugins** (`src/plugins/`, developer guide in `docs/plugins.md`): JSON-RPC 2.0 over two transports in `host.rs` (exe: JSON lines on stdin/stdout, started with `--rusty-plugin`; dll: `rusty_plugin_open/message/close` exports). `manifest.rs` reads `plugin.ini`; `mod.rs` finds plugins (`<exe dir>\plugins`, `%LOCALAPPDATA%\RustyExplorer\plugins`, `RE_PLUGINS_DIR`), starts them on first use per process, and answers their requests (log, status, notify, secrets, settings, open_url, refresh -> `WM_APP_PLUGINS`); `safe.rs` records crashes in `crashes.txt` (a DLL crash turns that plugin off, 3 in a row = safe mode, DLLs off); `catalog.rs` installs `plugin-<id>-v<ver>` GitHub releases; `window.rs` is Settings > Plugins. Calls into plugins block, so only from worker threads.
- `plugins/onedrive-sync` syncs by itself through Microsoft Graph (`onedrive` only shows what Microsoft's app does). `provides=background` makes the shell start it at once (`plugins::start_background`). Every process has a copy; the one holding the mutex syncs, the others read `status.json`/`state.jsonl` in the data folder and leave `cmd-*` files. `engine.rs` compares three sides (OneDrive's listing, the local scan, `Base` = both at the last sync): a change there must keep its rules (never overwrite a file changed on both sides, never read an unlistable folder as deleted, ask before mass deletions). `cloud.rs` is the online-only files (Cloud Files API, `cldapi.dll` loaded at run time; without the `cldflt` driver everything is downloaded): placeholders carry the real size and time, and one that is online-only and in sync is never read or uploaded. `graph.rs` is the client both use. In Rusty Explorer, `src/cloudfiles.rs` has the menu commands and `online_only(attrs)`: check it before reading a file for its icon, thumbnail or preview, or it gets downloaded.
- **Settings pages** (`src/cpanel/`): `settings.txt` is the catalogue read from Windows' Settings app (`C` category, `L` page link, `P` page, `G` group, `S` setting; checked by the `catalogue_is_whole` test). `engine.rs` resolves its texts and values, `pages.rs` draws the generic rows. Windows' own setting DLLs (`ISettingItem`) only run in the helper process `--settings-host` (`host.rs`), which may crash: the engine skips that setting and restarts it. **Never run it, or anything that loads those DLLs, on the user's PC to test: use a VM.** `native/` has one module per area with pages of our own (trait `Native`: `draw`, `act`, `slide`; `hides(id)` drops a generic row, `replaces()` drops them all and so loads no DLL); prefer them. Machine-wide changes go through `native::run_elevated(area, args)` -> `--settings-do <area> ...` -> that module's `elevated`, which must check its arguments; `--settings-apply` is the same for a generic setting. Values load off the UI thread with `Load<T>`. `--settings-shot <folder> <key,key|all>` draws pages to PNGs; `--control-panel <key or ms-settings:...>` opens one.
- **Calendar** (`src/calendar.rs`): events in `%APPDATA%\RustyExplorer\calendar.txt` (local + plugin calendars), sync with calendar plugins every 10 min (push pending changes, then pull with the plugin's sync token), reminders, the event editor; the day panel is in `flyouts.rs`.
- Plugin crates: `cargo build --release` / `cargo test --release` in `plugins/<id>`. Exe plugins can be tried by piping JSON lines to `<exe> --rusty-plugin`. The calendar plugins' built-in OAuth client IDs (`CLIENT_ID` consts) are empty until registered; users can set their own in the plugin settings.

## Rusty Task Manager (`apps/Rusty Task Manager/`)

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

## Rusty Calculator, Rusty Camera and Rusty Photos

- All include `shared/gui.rs` (Win32 bindings, theme, fonts, the `App` trait whose `paint`/`message` the window calls, settings, `crash.log`); their `build.rs` includes `shared/build_app.rs` (manifest and icon `.res`) and names its icon. Clickable areas are collected while painting (`hits`).
- Calculator: `calc.rs` is the engine without UI (Standard is left to right, the other modes use precedence), `convert.rs` the unit tables, `ui.rs` the keypads.
- Camera: `camera.rs` runs the capture thread, which owns the camera, publishes frames through `Shared` and posts `Event`s; a new capture waits for the previous one to release its device. `mf.rs` holds all COM calls, by vtable index.
- Photos: `wic.rs` reads and writes pictures (upright, sRGB, premultiplied BGRA), `work.rs` the decoding threads, which post `Event`s; never decode on the UI thread. `edit.rs` is the editor without UI: an `Edit` is a description, applied to the full-size original only when saving. Files are written through `files::replace` (whole or not at all). `install.rs` registers it for Settings > Default apps (HKLM, run by the installer); never write `UserChoice`. `--screenshot out.png [--edit --tab n] [--theme dark] [--dpi 144] <file or folder>` (`shot.rs`) draws the window to a PNG without showing it.

## Rusty Paint (`apps/Rusty Paint/`)

- Includes `shared/gui.rs` and `shared/build_app.rs` like the small apps above. `--screenshot out.png [--size 1240x820] [--dpi 144] [--theme dark] [--tool n] [--menu n] [--command Name] [--drag x,y,x,y] [--type text] [file]` draws the window off-screen (`shot.rs`); its `Stage` also drives the window in the tests.
- `doc.rs`: every change goes through `Editor` (`apply`, or `begin`/`end` for a drag), which keeps the whole `State` before it, so everything can be undone, bounded by memory. Bitmaps are 64x64 tiles behind `Arc`: a state costs only the tiles that changed. Never change `cur` outside of these calls.
- What is not placed yet (moved selection, text being typed, open curve or polygon) is part of the `State`; `State::resolved` places it, for the screen, saving and recovery alike.
- `files.rs` writes a temporary file, reads it back, then swaps it in; `ora.rs` + `zip.rs` are OpenRaster (`.ora`), `wic.rs` everything else. Whatever a format or file can't hold has to be said to the user (`Loaded::lost`, the warning in `ui.rs` `save_to`).
- `assoc.rs`: `--install`/`--uninstall` (run elevated by the installer) register it in Open with and Default apps; never touch `UserChoice`. Its test uses a private registry file: don't run the flags on the user's PC.

## Installer (`installer/`)

```
cargo build --release      # embeds ../apps/<name>/target/release/<exe>; build the apps first (build.ps1 does)
cargo test --release
target\release\rustify-my-windows.exe --list
```
- `src/apps.rs` is the single list of apps: `build.rs` and `src/catalog.rs` both `include!` it. Adding an app = a Cargo project under `apps/` + an entry there (+ the workflow's file list and `release.sh`). `warning` marks an unstable app: shown on its card and confirmed before the first install.
- `src/update.rs` (+ `http.rs` WinHTTP, `json.rs`): GitHub releases check, semver with pre-releases, download to `%LOCALAPPDATA%\RustifyMyWindows\updates`, then the normal elevated step with `payload=<dir>` (a newer downloaded installer runs it, replacing the Program Files copy). Installed copies run `--update-notify` at sign-in (HKLM Run value `RustifyMyWindowsUpdates`).
- `src/ops.rs`: a change runs in three phases: per-user uninstall steps (unelevated), then one elevated run of the same exe (`--apply install=.. remove=.. plugins+=.. plugins-=.. rp=.. rollback=.. log=<file>`: restore point, files in `%ProgramFiles%\Rustify My Windows\<App>\`, admin steps, shortcuts, Apps & features entry, `state.ini`), then per-user install steps. The elevated side reports through the log file; its last `ERROR: ` line is the failure.
- `RMW_PAYLOAD_DIR=<folder>` at build time embeds the exes (and `plugins\<id>\`) from one folder instead of each `target/release`; anything not built is left out with a warning. `RMW_GITHUB_TOKEN` lets the update check read a private repository.
- An existing installation: `ops::status` compares versions (`Newer` = left alone), `state::replaces_installed_installer` / `newer_installer_installed` compare the installers, `write_exe` swaps files whole, `apply_elevated` holds a global mutex. Keep downgrades impossible.
- Reinstall (`Plan.reinstall`, a subset of `install`): the exe is swapped, the rest of the app's folder is emptied and written again. A file in use is renamed to `.old` and deleted at the next restart (`delete_file_aside`), so an uninstalled app doesn't look installed; `cancel_pending_deletes` takes files that come back off Windows' list of deletes for the next restart. Always go through these: a plain `MOVEFILE_DELAY_UNTIL_REBOOT` on a name that is installed again deletes the new file.
- `src/cldflt.rs`: detects and repairs Windows' cloud files driver for the `onedrive-sync` plugin (plan flag `cldflt=1`, `--cloud-files`), only with SFC/DISM; it never fails an install.
- `src/restore.rs`: `SRSetRestorePointW` (srclient), lifting the one-per-day throttle for the call. Turning System Restore on and rolling back go through `src/wmi.rs` (the `SystemRestore` WMI class over COM): never Windows PowerShell, which doesn't start on a Windows without .NET Framework (tiny11).
- `src/ui.rs`: GDI window, follows the Windows light/dark app mode. `src/ffi.rs` holds every extern (raw-dylib).
- Installing for real changes the shell and Task Manager redirect of the machine: don't run `--install`/`--apply` to test unless asked.