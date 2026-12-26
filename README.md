# Rustify My Windows

Rust replacements for parts of Windows, and one installer that puts them in and takes them out
again. Every program lives in this repository under `apps/`, each its own Cargo project; Rusty
Explorer's official plugins are under `plugins/`.

| App | Version | Replaces |
| --- | --- | --- |
| **Rusty Explorer** (`rusty-explorer.exe`, [apps/Rusty Explorer](apps/Rusty%20Explorer)) | 0.4.0-beta | explorer.exe: taskbar, Start, tray, notifications and calendar, desktop, file manager, Open/Save As dialogs, snapping, screenshots, Control Panel, plugins |
| **Rusty Task Manager** (`rusty-taskmanager.exe`, [apps/Rusty Task Manager](apps/Rusty%20Task%20Manager)) | 0.6.0-beta | Task Manager and Resource Monitor |
| **Rusty Calculator** (`rusty-calculator.exe`, [apps/Rusty Calculator](apps/Rusty%20Calculator)) | 0.1.0-alpha | Calculator: standard, scientific, programmer, unit converter |
| **Rusty Camera** (`rusty-camera.exe`, [apps/Rusty Camera](apps/Rusty%20Camera)) | 0.1.0-alpha | Camera: photos and videos |
| **Rusty Photos** (`rusty-photos.exe`, [apps/Rusty Photos](apps/Rusty%20Photos)) | 0.1.0-alpha | Photos: picture viewer, gallery and editor |
| **Rusty Paint** (`rusty-paint.exe`, [apps/Rusty Paint](apps/Rusty%20Paint)) | 0.1.0-alpha | Paint: drawing with layers and transparency, for any picture Windows can read |
| **Installer** (`rustify-my-windows.exe`, [installer](installer)) | 0.7.0-beta | |

> **Rusty Explorer is beta**, and it replaces the whole desktop: expect bugs and crashes. The installer
> warns about it and asks again before installing it. Its logs (with crash and hang reports) are in
> `%LOCALAPPDATA%\RustyExplorer\logs`; send them with a problem report.

Like the apps, the installer uses no crates: every Windows API is declared by hand and the window
is drawn with GDI.

## Plugins

Rusty Explorer keeps features that not everyone wants in plugins, which the user turns on in
Control Panel > Rusty Explorer > Plugins. The installer includes the official ones with Rusty Explorer:

| Plugin | Adds |
| --- | --- |
| **OneDrive Sync** ([plugins/onedrive-sync](plugins/onedrive-sync)) | Two-way sync of a folder with OneDrive, for PCs without Microsoft's OneDrive app (tiny11, for example), with online-only files that download when opened, an icon near the clock with its progress and a tree to choose what stays on the PC, and a Status column. Needs a Microsoft [client ID](docs/plugins.md#oauth-client-ids) |
| **OneDrive** ([plugins/onedrive](plugins/onedrive)) | OneDrive accounts in the sidebar, and a Status column (synced, syncing, online-only, always on this device) |
| **Google Drive** ([plugins/google-drive](plugins/google-drive)) | Google Drive for desktop (My Drive, Shared drives, mirrored folders) in the sidebar, and a Status column |
| **Google Calendar** ([plugins/google-calendar](plugins/google-calendar)) | Google calendars in the clock flyout, synced both ways |
| **Microsoft Calendar** ([plugins/microsoft-calendar](plugins/microsoft-calendar)) | Outlook.com and Microsoft 365 calendars in the clock flyout, synced both ways |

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

**Updates.** Every app is released on its own on this repository's GitHub releases (tag
`<id>-v<version>`, e.g. `rusty-explorer-v0.1.0-alpha`). The installer window checks them when it
opens and offers **Download and install**; installed copies also check at sign-in and ask before
installing anything. Updates go through the same elevated step, restore point included. A newer
installer release replaces the copy in Program Files the same way, and the window goes on in the new one.

Running a newer `rustify-my-windows.exe` by hand works too: it finds what is installed and its
button says **Update**. Updating is safe to interrupt and to get wrong: files are written next to
the old ones and then swapped, downloads are checked against GitHub's SHA-256, an app whose setup
step fails goes back to the version it had, two changes can't run at once, and an older installer
never replaces newer apps or a newer installer. While the repository is
private, the check needs a token in `RMW_GITHUB_TOKEN`.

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
rustify-my-windows.exe --update-notify      sign-in check: asks only when there is an update
```

**Cloud files driver.** OneDrive Sync's online-only files need Windows' `cldflt` driver, which some
stripped-down Windows lack. When that plugin is chosen and the driver isn't running, the installer
asks to repair it: it turns the driver on, or restores its files with `sfc` and `DISM /RestoreHealth`,
which take them from Windows' component store or Windows Update. If this Windows was built without
the component, that can't bring it back, and the plugin downloads every file instead.

## Building

Windows, MSVC toolchain.

```
git clone https://github.com/joaquincabrerasimoes/RustifyMyWindows.git
cd RustifyMyWindows
.\build.ps1          # builds every app and plugin in release, then the installer -> dist\rustify-my-windows.exe
.\build.ps1 -Test    # and runs every project's tests
```

The installer embeds each app's `target\release` executable at build time (see
`installer/build.rs`); an app that has not been built is left out with a build warning and shows
as *Not in this build*. The official plugins (`plugins/<id>/plugin.ini` and their built entry
file) are embedded the same way. `RMW_PAYLOAD_DIR=<folder>` takes the executables from one folder
instead (plugins from `<folder>\plugins\<id>\`).

## Releases (GitHub Actions)

`.github/workflows/build.yml` builds every app and the installer and runs all tests on each push
and pull request. On `main` it then publishes whatever has a new version: bump `version` in a
project's `Cargo.toml` and that project gets a release `<id>-v<version>` with its files
(`-alpha`/`-beta` versions are marked as pre-releases). Installed copies pick it up as an update.
Each plugin is released the same way as `plugin-<id>-v<version>` (from its `plugin.ini`), which
Control Panel > Rusty Explorer > Plugins lists, installs and updates.

## Adding a program

1. Put its Cargo project under `apps/<name>`.
2. Add an entry to `installer/src/apps.rs` (name, exe, description, an optional warning, and the
   arguments the installer runs to integrate and un-integrate it, elevated or as the user).
3. Add it to `.github/workflows/build.yml` (files to collect) and `.github/scripts/release.sh`.
4. Give the app non-interactive `--install` / `--uninstall` style flags if it changes Windows
   settings, so that removing it leaves nothing behind.
