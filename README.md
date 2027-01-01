# Rustify My Windows

![Rustify My Windows: let your Windows rust. Free apps in place of Windows' own.](docs/images/banner.jpg)

Replacements for parts of Windows, written in Rust without any libraries, and one installer that
puts them in and takes them out again.

[See what each app and plugin adds before installing it.](docs/guide/README.md)

**To install:** download `rustify-my-windows.exe` from the
[latest release](https://github.com/joaquincabrerasimoes/RustifyMyWindows/releases/latest), run it and tick what you want. Every
app and plugin is inside, and it makes a System Restore point before each change.

Or keep the small [online installer](https://github.com/joaquincabrerasimoes/RustifyMyWindows/releases/tag/online-installer-v1.0.0), `rustify-my-windows-online.exe`: it
gets the newest version from GitHub each time you run it, and downloads only what you tick.

<table>
<tr>
<td width="50%"><img src="docs/images/files.png" alt="Files"><br><b>Files</b>: tabs, thumbnails, archives, FTP and fast transfers</td>
<td width="50%"><img src="docs/images/control-panel.png" alt="Control Panel"><br><b>Control Panel</b>: Windows' settings, the classic Control Panel and ours in one window</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/calendar.png" alt="Calendar"><br><b>Calendar</b>: with Google and Outlook accounts, if you want them</td>
<td width="50%"><img src="docs/images/task-manager.png" alt="Rusty Task Manager"><br><b>Rusty Task Manager</b>: processes, performance, GPU, virtual machines</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/paint.png" alt="Rusty Paint"><br><b>Rusty Paint</b>: layers, transparency and full undo</td>
<td width="50%"><img src="docs/images/photos.png" alt="Rusty Photos"><br><b>Rusty Photos</b>: viewer, gallery and editor</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/snipping-tool.png" alt="Rusty Snipping Tool"><br><b>Rusty Snipping Tool</b>: draw on, crop, copy the text of and share a screenshot</td>
<td width="50%"><img src="docs/images/notepad.png" alt="Rusty Notepad"><br><b>Rusty Notepad</b>: the classic one, with tabs if you want them</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/updates.png" alt="Updates"><br><b>Updates</b>: each app and plugin on its own, by hand or by itself</td>
<td width="50%"><img src="docs/images/transfer.png" alt="Transfers"><br><b>Transfers</b>: the speed as it goes, and more or fewer threads</td>
</tr>
</table>

## Apps

| App | Version | Replaces |
| --- | --- | --- |
| **Rusty Explorer** (`rusty-explorer.exe`, [apps/Rusty Explorer](apps/Rusty%20Explorer)) | 0.11.7-beta | explorer.exe: taskbar, Start, tray, notifications and calendar, desktop, file manager, Open/Save As dialogs, snapping, screenshots, Control Panel, plugins |
| **Rusty Task Manager** (`rusty-taskmanager.exe`, [apps/Rusty Task Manager](apps/Rusty%20Task%20Manager)) | 0.9.2-beta | Task Manager and Resource Monitor |
| **Rusty Calculator** (`rusty-calculator.exe`, [apps/Rusty Calculator](apps/Rusty%20Calculator)) | 0.4.3-alpha | Calculator: standard, scientific, programmer, unit converter |
| **Rusty Camera** (`rusty-camera.exe`, [apps/Rusty Camera](apps/Rusty%20Camera)) | 0.5.2-alpha | Camera: photos and videos |
| **Rusty Photos** (`rusty-photos.exe`, [apps/Rusty Photos](apps/Rusty%20Photos)) | 0.4.3-alpha | Photos: picture viewer, gallery and editor |
| **Rusty Paint** (`rusty-paint.exe`, [apps/Rusty Paint](apps/Rusty%20Paint)) | 0.4.2-alpha | Paint: drawing with layers and transparency, for any picture Windows can read |
| **Rusty Notepad** (`rusty-notepad.exe`, [apps/Rusty Notepad](apps/Rusty%20Notepad)) | 0.1.1-alpha | Notepad: the classic one, small and fast, with tabs if you want them |
| **Rusty Shell** (`rusty-shell.exe`, [apps/Rusty Shell](apps/Rusty%20Shell)), **experimental** | 0.1.0-alpha | For Rusty Explorer: Microsoft's `ShellAppRuntime.exe`, which it otherwise needs behind it for Settings and the Store. Optional, and not ticked in the installer |
| **Installer** (`rustify-my-windows.exe`, [installer](installer)) | 0.15.1-beta | |

> **Rusty Explorer is beta**, and it replaces the whole desktop: expect bugs and crashes. The installer
> warns about it and asks again before installing it. Its logs (with crash and hang reports) are in
> `%LOCALAPPDATA%\RustyExplorer\logs`.

Every Windows API is declared by hand and every window is drawn with GDI (or, if you turn it on for an
app, with the graphics card through Direct2D; experimental): no crates, no GUI
framework. All of it starts on a clean or stripped-down Windows, such as tiny11.

### New in this version

- **Command Palette** (Win+Alt+Space), **Color Picker** (Win+Shift+C) and **Always on top** (Win+Ctrl+T), with
  shortcuts you can change.
- **Keyboard**: Start, the Control Panel, the calendar and the notifications work with Tab, the arrows and Enter.
- **Store**: our apps and plugins, several installed at once with one administrator prompt.
- **Plugins for gaming devices**: Logitech mice, AULA keyboards and the SteelSeries Arctis Nova Pro Wireless,
  without the programs of their brands.
- **Widgets, Spotify and Phone Link**: a clock, meters, the weather, a puzzle, a small player and your phone, on
  the screen or in the taskbar ([pictures](#plugins)).
- **Pinned panels**: the calendar, the notifications and the panels of plugins can stay on the screen, where you drag
  them; they snap to the edges and to each other.
- **Live notifications**: cards with progress, a countdown and buttons, for transfers, focus sessions and
  [any program](docs/live-notifications.md) that wants one.
- **Wallpaper Engine** works on our desktop.
- **Menu of the taskbar**: its entries can be changed, like those of the right-click menu.
- **Updates**: every app and plugin is updated on its own from the Control Panel, with a notification when
  there is something new, and a changelog.
- **Control Panel**: Windows' settings, the classic Control Panel and the settings of all our apps in one
  window, with one search and three looks (Forged, Classic, Modern).
- **Taskbar**: separate network, volume, battery, notification and calendar panels that slide out from
  under it, a watch, a keyboard layout button, and buttons you can drag into order.
- **Personalization**: themes, own pictures, and a background per display.
- **App icons**: for each app, our icon or the original one of the Windows app it replaces.
- **Calendar**: a window with the whole month, and events with color tags, formatted notes, pictures,
  attachments, guests and the link to join the meeting. They can repeat every day, week, month or year.
- **Files**: thumbnails of pictures, videos and PDFs, and a speed graph for transfers.
- **Rusty Snipping Tool**: draw on, crop and share a screenshot from its notification.
- **Seven languages**: English, Spanish, Portuguese, French, German, Italian and Chinese, and
  [plain text files](docs/translating.md) to correct them or add yours.
- **It comes back by itself** when the desktop crashes or hangs.
- **New apps**: Rusty Calculator, Rusty Camera, Rusty Photos, Rusty Paint and Rusty Notepad.
- **Start and pins**: Windows' Calculator, Notepad and Snipping Tool open ours, with a switch for each.
- **Several accounts**: OneDrive Sync, Google Calendar and Microsoft Calendar can be signed in to more than
  one account at the same time. Each OneDrive has a folder of its own, which you choose, and the calendar
  shows which account every calendar and event is of.
- **OneDrive Sync**: a plugin for PCs without Microsoft's OneDrive app.
- **Rusty Task Manager**: memory of virtual machines against all they have, and Restart for the desktop.
- **Installer**: Reinstall and Uninstall for each app, and safe updates over what is installed.

The [Rusty Explorer README](apps/Rusty%20Explorer/README.md) has the full list of what it does.

## Plugins

Rusty Explorer keeps features that not everyone wants in plugins, which the user turns on in
Control Panel > Rustify My Windows > Plugins. The installer includes the official ones with Rusty Explorer.

<table>
<tr>
<td width="50%"><img src="docs/images/widgets.png" alt="Widgets"><br><b>Widgets</b>: clocks, meters, the weather and a picture puzzle</td>
<td width="50%"><img src="docs/images/battery-monitor.png" alt="Battery Monitor"><br><b>Battery Monitor</b>: every wireless device, with the icons you choose on the taskbar</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/logitech.png" alt="Logitech"><br><b>Logitech</b>: speeds, lights, buttons and profiles of the mouse, without G HUB</td>
<td width="50%"><img src="docs/images/steelseries.png" alt="SteelSeries"><br><b>SteelSeries</b>: equalizer, microphone and base station of the Arctis Nova Pro Wireless</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/aula.png" alt="AULA"><br><b>AULA</b>: the lights of the keyboard, key by key if you want</td>
<td width="50%"><img src="docs/images/spotify-phone-live.png" alt="Phone Link, Spotify and live notifications"><br><b>Phone Link</b> and <b>Spotify</b>, beside three <b>live notifications</b> of Rusty Explorer</td>
</tr>
<tr>
<td colspan="2"><img src="docs/images/voicemeeter.png" alt="Voicemeeter"><br><b>Voicemeeter</b>: strips and buses, with the apps that play into each</td>
</tr>
</table>

The devices, names and numbers in these pictures are made up.

| Plugin | Version | Adds |
| --- | --- | --- |
| **OneDrive Sync** ([plugins/onedrive-sync](plugins/onedrive-sync)) | 0.3.3-alpha | Two-way sync of a folder with OneDrive, for PCs without Microsoft's OneDrive app (tiny11, for example). Online-only files that download when opened, an icon near the clock with its progress and a tree to choose what stays on the PC, and a Status column |
| **OneDrive** ([plugins/onedrive](plugins/onedrive)) | 0.3.4 | For PCs with Microsoft's OneDrive app: its accounts in the sidebar, and a Status column (synced, syncing, online-only, always on this device) |
| **Google Drive** ([plugins/google-drive](plugins/google-drive)) | 0.3.4 | Google Drive for desktop (My Drive, Shared drives, mirrored folders) in the sidebar, and a Status column |
| **Voicemeeter** ([plugins/voicemeeter](plugins/voicemeeter)) | 0.2.2-alpha | The strips and buses of Voicemeeter, with levels, routing, devices and the apps that play into them: a tab in the volume panel, or a wide panel of its own with an icon on the taskbar, which can be pinned to the screen |
| **Phone Link** ([plugins/phone-link](plugins/phone-link)) | 0.1.2-alpha | The phone linked with Microsoft's Phone Link app: battery, messages, calls, sending files and what is recent, in a panel that can be pinned to the screen, with an icon on the taskbar |
| **Battery Monitor** ([plugins/battery-monitor](plugins/battery-monitor)) | 0.2.4-alpha | The batteries of wireless mice, keyboards, headsets and controllers: an icon on the taskbar for all of them or one for each, with the style and colors you choose, panels and warnings |
| **Widgets** ([plugins/widgets](plugins/widgets)) | 0.3.2-alpha | Small things for the screen, like the gadgets of Windows 7: a clock of any time zone, meters of the CPU and the graphics card, the weather ([Open-Meteo](https://open-meteo.com/)), also inside the taskbar, and a picture puzzle |
| **Spotify** ([plugins/spotify](plugins/spotify)) | 0.1.2-alpha | A small player for the installed Spotify app, inside the taskbar and on the screen: cover, title, progress, previous, pause and next. Without signing in |
| **Logitech** ([plugins/logitech](plugins/logitech)) | 0.3.1-alpha | Battery, power, pointer speeds, reports per second, lights, buttons and profiles of Logitech mice, and the picture, lens and field of view of its cameras, such as the BRIO, without Logitech's programs: a panel that can be pinned to the screen |
| **AULA** ([plugins/aula](plugins/aula)) | 0.3.1-alpha | Effects, brightness, speed, the color of each key and what each key does, of the AULA F75, F87 Pro, F99, F99 Pro and F108 with their cable: a panel that can be pinned to the screen |
| **SteelSeries** ([plugins/steelseries](plugins/steelseries)) | 0.2.2-alpha | Both batteries, equalizer, microphone, line out and base station of the Arctis Nova Pro Wireless, without SteelSeries GG: a panel that can be pinned to the screen |
| **Focusrite** ([plugins/focusrite](plugins/focusrite)) | 0.1.1-alpha | Gain, 48V, instrument, Air, Clip Safe and levels of the inputs of a Scarlett Solo, 2i2 or 4i4 of the 4th generation, without Focusrite Control: a panel that can be pinned to the screen. Needs Focusrite's driver |
| **Google Calendar** ([plugins/google-calendar](plugins/google-calendar)) | 0.3.5 | Google calendars under the clock, synced both ways, with event colors, formatted notes, attached links, guests and Meet links. Needs a [client ID](docs/plugins.md#oauth-client-ids) |
| **Microsoft Calendar** ([plugins/microsoft-calendar](plugins/microsoft-calendar)) | 0.3.4 | Outlook.com and Microsoft 365 calendars under the clock, synced both ways, with categories, formatted notes, pictures, attachments, guests and Teams links. |

The Store (Control Panel > Rustify My Windows) installs, updates and uninstalls the apps and the plugins, one or several at once, without the
installer; uninstalling asks whether to keep or delete their settings and data. It can also take plugins from any GitHub repository
you add, a private one too with a key of yours, and keeps them updated.

Plugins are programs in any language (their own process) or DLLs (inside Rusty Explorer: faster,
but a crash takes it down; three crashes in a row start it in safe mode with DLL plugins off).
[docs/plugins.md](docs/plugins.md) is the guide to writing one.

## The installer

`rustify-my-windows.exe` lists every app with a checkbox. A ticked box means the app should be
installed, so the same window installs, updates and uninstalls:

- **Install** copies the app (and, for Rusty Explorer, the official plugins ticked under it) to
  `%ProgramFiles%\Rustify My Windows\<App>\`, runs the app's own
  integration step (Rusty Explorer becomes the sign-in shell and folder handler for your account;
  Rusty Task Manager takes over Ctrl+Shift+Esc through the taskmgr.exe Image File Execution
  Options), and adds Start menu shortcuts and an *Apps & features* entry.
- **Reinstall** (on each installed app, or the main button when everything is up to date) puts an app
  back from scratch, even in the same version: its files are deleted and written again and its
  integration is set up again. Your settings and files stay.
- **Uninstall** (on each installed app, or **Uninstall all**) removes it, undoing its integration
  first; unticking it and applying does the same. Plugins are ticked and unticked the same way. When
  Rusty Explorer is on screen, the installer offers to go back to Windows Explorer right away.
- **Switch now**: after Rusty Explorer is installed or updated, the installer asks whether to
  switch to it right away (the running taskbar and desktop, Windows Explorer or an older Rusty
  Explorer, close and the new one starts with `--replace`); otherwise it starts at the next sign-in.
- **Restore points**: before any change it creates a System Restore point (turning System Restore
  on for the system drive if it is off). The points are recorded in
  `%ProgramFiles%\Rustify My Windows\state.ini`, and **Undo with System Restore…** uninstalls
  everything and rolls Windows back to the point made before the first install.

Only the steps that need administrator rights run elevated (one UAC prompt per change). Per-user
settings are made by the unelevated process, so they go to the signed-in account.

**Updates.** Each version is two GitHub releases: `v<version>`, the installer with everything inside, and
`rustify-my-windows-v<version>`, the update files: every app and plugin on its own. What stays on your PC is a small copy of the
installer without the apps. It looks at the releases when you sign in and every 6 hours, compares the
version of each app and plugin, and shows a notification and an icon near the clock when something is
new. **Control Panel > Rustify My Windows > Updates** lists everything there is, what is installed and
what can be updated, one by one or all at once; only what changed is downloaded. The options are there
too: not looking automatically (nothing runs in the background then), no notifications, and installing
automatically. That last one is off by default; when on, a service that only runs while it updates
installs new versions without asking, open programs keep running, and the page offers to restart them.
Without Rusty Explorer, the installer's own window has the same. [CHANGELOG.md](CHANGELOG.md) says what changed; the Control Panel
shows it too.

Running a newer `rustify-my-windows.exe` by hand works too: it finds what is installed and its
button says **Update**. Updating is safe to interrupt and to get wrong: files are written next to
the old ones and then swapped, downloads are checked against GitHub's SHA-256, an app whose setup
step fails goes back to the version it had, two changes can't run at once, and an older installer
never replaces newer apps or a newer installer.

```
rustify-my-windows.exe                      choose apps in a window
rustify-my-windows.exe --uninstall-ui       the same window, every app unticked (Apps & features uses this)
rustify-my-windows.exe --list               apps, versions and what is installed
rustify-my-windows.exe --install <ids|all>  install or update, e.g. --install rusty-taskmanager
rustify-my-windows.exe --reinstall <ids|all>  from scratch, also in the same version (all = the installed ones)
rustify-my-windows.exe --uninstall <ids|all>
    --plugins <ids|all|none>                which plugins the installed apps have, e.g. --plugins onedrive
                                            (a new install without it gets them all)
    --no-restore-point                      skip the restore point
    --cloud-files                           repair Windows' cloud files driver (cldflt) if it's missing
                                            or disabled; also works alone
rustify-my-windows.exe --check-updates      list newer releases on GitHub
rustify-my-windows.exe --update             download and install them
rustify-my-windows.exe --auto-update <on|off>  install new versions by themselves (off by default)
rustify-my-windows.exe --watch              from sign-in: tells when there is an update
```

**The online installer.** `rustify-my-windows-online.exe` has nothing inside. It gets the installer window of the
newest release, checks it against GitHub's SHA-256 and opens it; that one downloads the apps you tick. So it never gets
old: a copy from a year ago still installs everything there is today. It takes the same options as above
(`rustify-my-windows-online.exe --install all`). Without internet it says so, and offers the installer that is already on the
PC or the page of the one with everything inside.

**Bugs.** Report them on [GitHub](https://github.com/joaquincabrerasimoes/RustifyMyWindows/issues), or from
**Control Panel > Rustify My Windows > Report a bug**, which fills in the program and the versions. The
same page shows where the logs are; nothing is sent by itself.

**Cloud files driver.** OneDrive Sync's online-only files need Windows' `cldflt` driver, which some
stripped-down Windows lack. When that plugin is chosen and the driver isn't running, the installer
asks to repair it: it turns the driver on, or restores its files with `sfc` and `DISM /RestoreHealth`,
which take them from Windows' component store or Windows Update. If this Windows was built without
the component, that can't bring it back, and the plugin downloads every file instead.

## Building

How changes are tested and released: [docs/releasing.md](docs/releasing.md).

Windows, MSVC toolchain.

```
git clone https://github.com/joaquincabrerasimoes/RustifyMyWindows.git
cd RustifyMyWindows
.\build.ps1          # builds every app and plugin in release, then the installer -> dist\rustify-my-windows.exe
.\build.ps1 -Test    # and runs every project's tests
```

`updater/` is the installer built without anything inside: the copy that stays on the PC. The installer
embeds it, and each app's `target\release` executable at build time (see
`installer/build.rs`); an app that has not been built is left out with a build warning and shows
as *Not in this build*. The official plugins (`plugins/<id>/plugin.ini` and their built entry
file) are embedded the same way. `RMW_PAYLOAD_DIR=<folder>` takes the executables from one folder
instead (plugins from `<folder>\plugins\<id>\`).

## Releases (GitHub Actions)

`.github/workflows/build.yml` runs `build.ps1` on each push to `main` and on pull requests, and keeps
`rustify-my-windows.exe` as the artifact of the run. On `main`, a new `version` in
`installer/Cargo.toml` also makes two releases (`.github/scripts/release.sh`): `v<version>`, the one to
download, with only the installer and the version's section of `CHANGELOG.md` as the notes; and
`rustify-my-windows-v<version>`, which installed copies update from: every app and plugin as a file of its
own and their index `packages.json` with versions and checksums. Installed copies look for that tag name, so it stays. `build.ps1` leaves the same files in `dist\release`. So a change in an app or plugin ships with
a new version of the installer too, and is installed on its own.

`.github/workflows/online.yml` builds the online installer (`online/`) and releases it as `online-installer-v<version>`. Only
a tag with that name starts it, as it changes when `online/` does, not with each version.

## Adding a program

1. Put its Cargo project under `apps/<name>`.
2. Add an entry to `installer/src/apps.rs` (name, exe, description, an optional warning, and the
   arguments the installer runs to integrate and un-integrate it, elevated or as the user).
3. Give the app non-interactive `--install` / `--uninstall` style flags if it changes Windows
   settings, so that removing it leaves nothing behind.

## License

Copyright (C) 2026 joaquincabrerasimoes

Rustify My Windows is free software: you can use it, change it and share it under the terms of the
[GNU General Public License, version 3](LICENSE). Whoever shares a changed version has to share its source
under the same license. It comes without any warranty.

Windows is a trademark of Microsoft. This project isn't made or endorsed by Microsoft.

The names and search words of the emoji panel come from Unicode's CLDR, under the
[Unicode license](apps/Rusty%20Explorer/src/emoji-LICENSE.txt).
