# BetterShell

A from-scratch replacement for `explorer.exe`, written in Rust with **zero external crates**. All Win32/COM bindings are hand-written. The release binary is a single ~1.6 MB exe.

## What it replaces

| Area | Features |
|---|---|
| **Taskbar** | One per monitor (optional). Pinned apps and running windows are grouped by app (AUMID or exe). Activate, minimize, cycle, close and pin/unpin from the menu. Optional window titles, top/bottom placement, auto-hide, fullscreen detection, flashing windows, minimize-animation rects, work-area reservation and `SHAppBarMessage` queries. |
| **Notification area** | Implements the `Shell_NotifyIcon` protocol (`Shell_TrayWnd` + WM_COPYDATA) with v3/v4 mouse forwarding, overflow panel, tooltips and `Shell_NotifyIconGetRect`. Built-in network, volume (Core Audio, scroll to change), battery and clock widgets. |
| **Notifications** | Tray balloons and internal events become toasts. The notification center has a month calendar and Do Not Disturb. Other processes can post notifications through IPC. |
| **Start menu** | Lists every installed app (`shell:AppsFolder`, desktop and packaged). Pins, instant search (prefix, word and acronym matching), settings pages, Run, file search and web search. User and power menus (lock, sign out, sleep, hibernate, restart, shut down). Run dialog. |
| **Desktop** | Wallpaper decoded with WIC (fill/fit/stretch/center/tile/span, per monitor). Desktop icons from the user and public Desktop folders, plus This PC and Recycle Bin. Selection, rubber band, open, rename, delete, shell context menus, drag & drop, live refresh. |
| **Hotkeys** | Win, Win+E/R/D/M/I/X/S/A/N, Win+1..9, Win+arrows (snap), Win+Shift+S, Ctrl+Shift+Esc. |
| **File manager** | Tabs, breadcrumbs plus an editable address bar, search, details/large-icons views, sortable resizable columns, rubber-band selection, inline rename, type-ahead, native shell context menus, drag & drop in and out, and clipboard interop with Explorer. |
| **Sidebar** | Fully customizable. Sections can be added, renamed, reordered, hidden, collapsed or deleted. Items can be added, renamed, moved, re-pointed or dragged in to pin. Auto-filled Drives and Network sections. |
| **Network** | Map or disconnect network drives (with credentials), browse `\\server` shares, add saved network locations, and add FTP servers as network locations. FTP passwords are DPAPI-encrypted. FTP is a full browse/search/copy/move/rename/delete target. |
| **Transfers** | Multithreaded copy, move and delete engine. Files ≥64 MB are split into 16 MB chunks copied in parallel. Rotational disks are detected and handled single-threaded. Parallel FTP connections. Conflict policies (ask/replace/skip/keep both/keep newer), pause, cancel, speed and ETA. |

## Usage

```
bettershell.exe                 run as the shell for this session (asks, then replaces Explorer)
bettershell.exe --replace       same, without asking
bettershell.exe --explorer [p]  file manager only (also: a path, /select,<file>, /e,<path>)
bettershell.exe --install       use BetterShell as the sign-in shell and folder handler
bettershell.exe --uninstall     go back to explorer.exe at next sign-in
bettershell.exe --restore-explorer
bettershell.exe --shell-test    shell UI next to Explorer, without taking over (development)
```

To switch back at any time, right-click the taskbar and choose **Exit BetterShell (switch back to Explorer)**.

Settings are stored in `%APPDATA%\BetterShell\config.ini`. The log is `%TEMP%\bettershell.log`.

## Build and test

```
cargo build --release
cargo test --release                                            # transfer engine tests
set BS_FTP_URL=ftp://user:pass@127.0.0.1:2121/ && cargo test --release   # adds the FTP round-trip test
```
