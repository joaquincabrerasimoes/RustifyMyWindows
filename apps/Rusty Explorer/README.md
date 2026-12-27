# Rusty Explorer

A from-scratch replacement for `explorer.exe`, written in Rust with **zero external crates**. All Win32/COM bindings are hand-written. The release binary is a single exe.

## What it replaces

| Area | Features |
|---|---|
| **Taskbar** | One per monitor (optional). Pinned apps and running windows are grouped by app (AUMID or exe). Activate, minimize, cycle, close and pin/unpin from the menu. Any screen edge (bottom, top, left, right) with start or centered alignment. Hovering a running app shows live DWM previews of its windows (click to switch, X or middle click to close). Optional window titles, auto-hide, fullscreen detection, flashing windows, minimize-animation rects, work-area reservation and `SHAppBarMessage` queries. |
| **Notification area** | Implements the `Shell_NotifyIcon` protocol (`Shell_TrayWnd` + WM_COPYDATA) with v3/v4 mouse forwarding, overflow panel, tooltips and `Shell_NotifyIconGetRect`. Built-in network, volume (Core Audio, scroll to change), battery and clock widgets. |
| **Panels** | Each icon opens its own. **Network**: wired connections, Wi-Fi and Bluetooth with their switches and lists, airplane mode, hotspot. **Volume**: the sound mixer. **Quick settings** (also Win+A): media controls, accessibility, project, cast, live captions and nearby sharing, plus energy saver, night light and brightness on a PC without a battery. **Battery** (only on devices with one): charge and time left, energy saver, night light, brightness, the power plan (Balanced, Power saver, High performance; a missing one is created), and a button to Power Options in the Control Panel. |
| **Sound mixer** | The volume icon's panel: output and input devices (click to make default for every role, via `IPolicyConfig`), master and microphone levels, every app using audio with its icon, volume, mute, live peak meter and its own output and input device (`IAudioPolicyConfigFactory`, as Windows' App volume page). With **Voicemeeter** running (Remote API, `VoicemeeterRemote64.dll` loaded at runtime), the volume icon drives a chosen bus and the mixer adds every strip (gain, mute, A1..B3 routing, device) and bus (gain, mute, device), with levels; apps show the strip their device feeds. Control Panel > Rusty Explorer > Audio. |
| **Notifications** | Tray balloons and internal events become toasts. The bell opens the notification center, with Do Not Disturb. Other processes can post notifications through IPC. |
| **Keyboard layouts** | With two or more, a button in the taskbar shows the one in use and opens the list. Win+Space goes through them (with Shift, backwards). Input methods (Japanese, Chinese...) are in it too. |
| **Themes and backgrounds** | Control Panel > Personalization: click a theme to change the background, colors and dark or light mode of Windows and Rusty Explorer. Windows' own pictures are shown where they are installed, next to six of Rusty Explorer's. One background on all displays, or a different one on each. |
| **App icons** | Control Panel > Rusty Explorer > App icons: for folders, Control Panel, Task Manager, Paint, Photos, Camera, Calculator, Snipping Tool and Calendar, the icon of Rustify My Windows or the original one of the Windows app it replaces, one by one or all at once. Windows' icons are read from this PC, so an app that Windows doesn't have here may not offer its own. Changes show at once in windows, the taskbar, Start and shortcuts (not on Windows' own taskbar and Start). |
| **Clock** | Click the clock for a watch with the seconds (analog, digital or both) above the calendar (click its header for month, year and decade views). The gear opens Control Panel > Date & time, with the choice of watch and the formats of dates and times. |
| **Calendar** | Click a day under the clock to see its events, and add, edit or delete them (title, all-day or times, location, which calendar, color tags, notes with format, links and pictures, and attachments). Days with events have a dot. Events live on this PC, and calendar plugins (Google Calendar, Microsoft Calendar) sync theirs both ways every 10 minutes and when the flyout opens; reminders come as notifications. Control Panel > Date & time has the default calendar for new events and which calendars are shown (also in an event's menu: hide the holidays, for example). The button next to the gear opens the **Calendar** window: the whole month with the events written in their days, a small month to move around, and the calendars to show. An event of Google or Microsoft also shows its guests and the link of its meeting. |
| **Plugins** | Control Panel > Rusty Explorer > Plugins: turn plugins on and off, change their settings (sign-in buttons, encrypted secrets), and remove them. Plugins add sidebar items, a file-list column for their folders, and calendars. A plugin is a program in any language (its own process, can't crash the explorer) or a DLL (in-process: faster, with a warning before it's turned on). A crash inside a DLL turns it off, and three crashes in a row start Rusty Explorer in **safe mode** with every DLL plugin off. The official plugins (OneDrive, OneDrive Sync, Google Drive, Google Calendar, Microsoft Calendar) come with the installer; [docs/plugins.md](../../docs/plugins.md) explains how to write one. |
| **Start menu** | Lists every installed app (`shell:AppsFolder`, desktop and packaged). Pins, instant search (prefix, word and acronym matching), settings pages, Run, file search and web search. New apps appear by themselves (Start menu folders are watched). Rusty Calculator can be made the default calculator in Control Panel > Rusty Explorer > General. User and power menus (lock, sign out, sleep, hibernate, restart, shut down). Run dialog. |
| **Desktop** | Wallpaper decoded with WIC (fill/fit/stretch/center/tile/span, per monitor). Desktop icons from the user and public Desktop folders, plus This PC and Recycle Bin. Selection, rubber band, open, rename, delete, shell context menus, drag & drop, live refresh. Icon arrangement like Windows (View menu or Settings): **Auto arrange** (columns from the top left, by name), or free placement where you drag icons anywhere on any monitor, either **aligned to the grid** (collisions go to the nearest free cell, with a preview while dragging) or at the exact spot. Dragging onto a folder or the Recycle Bin moves the files there; dragging off the desktop becomes a normal file drag; files dropped from other windows land where they were dropped. Positions are kept per file in `desktop-icons.ini` (DPI-independent; icons from a monitor that is gone come back to the main one). |
| **Snapping** | Drag a window to an edge or corner for halves, quarters or maximize, with a frosted preview; edges shared with another monitor work too. While dragging, a handle at the top centre slides down the Snap Layouts bar: recent snap groups first, then six layouts, with the window shrunk to a thumbnail at the cursor. Win+Z layout picker, Snap Assist with live thumbnails to fill the remaining zones, double-click the top or bottom border for vertical maximize, and snapped windows get their size back when dragged away. Set `BS_SNAP_LOG=1` to log every drag. |
| **Screenshots and recording** | Win+Shift+S: frozen-screen overlay with rectangle, window, full-screen and free-form modes. Screenshots go to the clipboard and `Pictures\Screenshots`. Video mode records an area to MP4 (H.264 + AAC, Media Foundation) in `Videos\Screen Recordings`, with microphone and system-sound toggles. |
| **Rusty Snipping Tool** | Click the notification of a screenshot to edit it: pen, highlighter, eraser, shapes, crop, undo, text recognition (where Windows has it), Edit in Paint or another program, save as, copy, share, print. New takes another snip, with a delay of 3, 5 or 10 seconds. The saved screenshot only changes when you save over it. For a recording: play, open its folder, copy, save as, share. |
| **Hotkeys** | Win, Win+E/R/D/M/I/X/S/A/N/Z, Win+1..9, Win+arrows (snap), Win+Shift+S, Ctrl+Shift+Esc. |
| **File manager** | Tabs, breadcrumbs plus an editable address bar, search, details, large and extra-large icon views with thumbnails of pictures, videos and the first page of PDFs, which it makes itself in a separate process (videos on the graphics card) and keeps on disk for the next time; other files, and formats Windows has no codec for, use the thumbnail handlers installed in Windows, two buttons at the end of the status bar to switch between details and thumbnails, a modern title bar (tabs in the caption, default) or the standard one, sortable resizable columns, rubber-band selection, inline rename, type-ahead, native shell context menus, drag & drop in and out, and clipboard interop with Explorer. |
| **Open and Save As dialogs** | Apps show the file manager when they open or save a file: the app's title, file name, file types (filter the list; Save As adds and swaps the extension), start folder and its own extra controls (check boxes, combo boxes, buttons, menus), Enter/double-click to accept, overwrite prompt. Two routes, so it covers nearly every app: a per-user COM class for `IFileOpenDialog`/`IFileSaveDialog` points apps at a small proxy DLL ([`filedialog/`](filedialog), 64- and 32-bit, embedded in the exe) that shows `--pick` and answers the app's calls; and, while the shell runs, Office (whose App-V registry hides per-user classes) and `GetOpenFileName`/`GetSaveFileName` apps get their Windows dialog made invisible and driven with the choice. Elevated apps keep the Windows dialog. Control Panel > Rusty Explorer > General > Open and Save As dialogs; logs in `filedialog.log` (the DLL) and the `pick` logs. |
| **Context menu** | Our own Fluent right-click menu for files, folders, several items, folder backgrounds and the desktop (opens in under 10 ms). Fully configurable in **Customize context menu** (from the menu itself or `--customize-menu`): reorder, separators, submenus, show/hide and relabel every built-in (open, open with, cut/copy/paste, copy as path, rename, delete, create shortcut, new from the registry's ShellNew types, compress to / extract ZIP with Windows' zip folder, send to, terminal, pin to sidebar, always keep on this device / free up space for cloud files, view/sort, properties...), your own commands with `%path%` `%paths%` `%dir%` `%name%` `%ext%` placeholders, filters by files/folders/background/desktop/extension and run-as-admin, native shell items promoted to the top level or hidden. The native shell menu stays available under **More options** (built only when opened), with Shift+right-click, or as the default via a setting. Stored in `contextmenu.ini`. |
| **Sidebar** | Fully customizable. Sections can be added, renamed, reordered, hidden, collapsed or deleted. Items can be added, renamed, moved, re-pointed or dragged in to pin. Auto-filled Drives and Network sections. |
| **Network** | Map or disconnect network drives (with credentials), browse `\\server` shares, add saved network locations, and add FTP servers as network locations. FTP passwords are DPAPI-encrypted. FTP is a full browse/search/copy/move/rename/delete target. |
| **Transfers** | Multithreaded copy, move and delete engine. Files ≥64 MB are split into 16 MB chunks copied in parallel. Rotational disks are detected and handled single-threaded. Parallel FTP connections. Conflict policies (ask/replace/skip/keep both/keep newer), pause, cancel, speed and ETA. **More details** shows a graph of the speed over the progress, the folders and what is left. |
| **Control Panel** | One window for every setting: Rusty Explorer's own (the **Rusty Explorer** section: desktop and colors, taskbar, File Explorer, screen capture, audio, plugins...), the pages of Windows' Settings and the classic Control Panel, all in one search, with the icons of the Windows it runs on. The three sections of the sidebar (Rusty Explorer, Settings, Control Panel) open and close, and three looks are on the Rusty Explorer page: **Forged**, **Classic** (like the Control Panel) and **Modern** (like Settings). Two buttons at the bottom of the sidebar open Windows' original Control Panel and Settings. Category view with tasks, All items (large/small icons) with every item of the real Control Panel namespace, third-party items included, and search. Classic applets open through `rundll32 shell32.dll,Control_RunDLL` and registered commands; the views Windows hosts inside Explorer have native pages (Programs and Features with uninstall/change/repair, System, Network and Sharing Center, Devices and Printers, Power Options), a Settings equivalent or a task page. Explorer-style Control Panel arguments (`shell:::{26EE0668-...}`, category and item GUIDs) open it. |
| **Settings** (in the Control Panel) | The pages of Windows' Settings app, under the same categories: System, Bluetooth & devices, Network & internet, Personalization, Apps, Accounts, Time & language, Gaming, Accessibility, Privacy & security and Windows Update, all of them in the search. Changes are made at once; those that affect the whole PC ask for administrator rights. A new display mode goes back by itself after 15 seconds unless it's kept. `ms-settings:` addresses open the same pages. A few things only Microsoft's own parts can do (setting up Windows Hello, signing in to a Microsoft account, activation, the Insider program, choosing default apps, which Windows signs); those rows open Windows Settings. |

## Usage

```
rusty-explorer.exe                 run as the shell for this session (asks, then replaces Explorer)
rusty-explorer.exe --replace       same, without asking
rusty-explorer.exe --explorer [p]  file manager only (also: a path, /select,<file>, /e,<path>)
rusty-explorer.exe --control-panel [page]   Control Panel (home, all, programs, system, network, devices, power, a category, Microsoft.X, x.cpl,
                                            ms-settings:<page> or a page key of src/cpanel/settings.txt)
rusty-explorer.exe --install       use Rusty Explorer as the sign-in shell, folder handler and Open/Save As dialog
rusty-explorer.exe --file-dialogs on|off   only the Open / Save As dialogs, for this user
rusty-explorer.exe --uninstall     go back to explorer.exe at next sign-in
rusty-explorer.exe --restore-explorer
rusty-explorer.exe --shell-test    shell UI next to Explorer, without taking over (development)
rusty-explorer.exe --startup-plan <file>   write the sign-in apps it would start, without starting them
rusty-explorer.exe --settings      open Rusty Explorer's settings in the Control Panel
rusty-explorer.exe --snip          open the screenshot / recording overlay
rusty-explorer.exe --snip-editor [file]   open Rusty Snipping Tool, with a picture or recording
rusty-explorer.exe --customize-menu   edit the right-click menu
rusty-explorer.exe --record-test <secs> <out.mp4>   record the screen without UI (encoder check)
rusty-explorer.exe --calendar       the Calendar window
rusty-explorer.exe --quick-shot <folder>   draw the taskbar's panels to PNG files (development)
rusty-explorer.exe --snip-shot <folder>    draw Rusty Snipping Tool to PNG files (development)
rusty-explorer.exe --mixer-test    open the sound mixer on its own (development)
rusty-explorer.exe --dialog-test   only the Open/Save As takeover of Office and classic dialogs (development)
rusty-explorer.exe --pick <request> <window>   the picker itself, started by the file dialog DLL
rusty-explorer.exe --audio-probe [file]   write the audio devices, sessions and Voicemeeter state it reads (read-only)
```

To switch back at any time, right-click the taskbar and choose **Exit Rusty Explorer (switch back to Explorer)**.

Settings are stored in `%APPDATA%\RustyExplorer\config.ini` and the right-click menu in `contextmenu.ini` next to it (`BS_CONFIG_DIR` overrides the folder). Logs are in `%LOCALAPPDATA%\RustyExplorer\logs`, one file per process (`<date>_<time>_<role>_<pid>.log`), with crash and hang reports, symbolized stacks and minidumps (`.dmp`). Control Panel > Rusty Explorer > General sets how detailed they are and opens the folder; `RE_LOG=error|warn|info|debug|trace` overrides it. When reporting a problem, send the newest `shell` log and any `.dmp` next to it.

## Performance

Measured on a 16-core machine with an NVMe SSD (Windows 11). Every figure is the best or typical of several runs.

| Task | Rusty Explorer | Reference |
|---|---|---|
| List `C:\Windows\System32` (5,029 items) | 1.7 ms | .NET `GetFileSystemEntries` 3.3 ms, `Get-ChildItem` 51 ms |
| List `C:\Windows\WinSxS` (24,639 items) | 21 ms | .NET 34 ms, `Get-ChildItem` 361 ms |
| Copy 1.2 GB (one 1 GB file + 3,000 small files) | 1.11–1.21 s | `robocopy /MT:8` 1.08–1.17 s, single-thread robocopy 2.31 s, `Copy-Item` 2.65 s |
| Copy a single 1 GB file | 0.35 s | `robocopy /MT:8` 0.27 s |
| Open a file manager window on System32 | 60–77 ms | new `explorer.exe` window 370–825 ms |
| File manager memory (System32 open) | 5.6 MB private | — |

Run the benchmarks with `cargo test --release -- --ignored --nocapture bench_`. For `bench_copy`, set `BS_BENCH_SRC` and `BS_BENCH_DST`.

## Build and test

```
cargo build --release
cargo test --release                                            # transfer engine tests
set BS_FTP_URL=ftp://user:pass@127.0.0.1:2121/ && cargo test --release   # adds the FTP round-trip test
```
