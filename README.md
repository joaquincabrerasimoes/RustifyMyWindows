# Rustify My Windows

Rust replacements for parts of Windows, and one installer that puts them in and takes them out
again. Each program is its own repository, included here as a git submodule under `apps/`.

| App | Replaces | Repository |
| --- | --- | --- |
| **Rusty Explorer** (`rusty-explorer.exe`) | explorer.exe: taskbar, Start, tray, notifications, desktop, file manager, snapping, screenshots, Control Panel | [rusty-explorer](https://github.com/joaquincabrerasimoes/rusty-explorer) |
| **Rusty Task Manager** (`rusty-taskmanager.exe`) | Task Manager and Resource Monitor | [rusty-taskmanager](https://github.com/joaquincabrerasimoes/rusty-taskmanager) |

Like the apps, the installer uses no crates: every Windows API is declared by hand and the window
is drawn with GDI.

## The installer

`rustify-my-windows.exe` lists every app with a checkbox. A ticked box means the app should be
installed, so the same window installs, updates and uninstalls:

- **Install** copies the app to `%ProgramFiles%\Rustify My Windows\<App>\`, runs the app's own
  integration step (Rusty Explorer becomes the sign-in shell and folder handler for your account;
  Rusty Task Manager takes over Ctrl+Shift+Esc through the taskmgr.exe Image File Execution
  Options), and adds Start menu shortcuts and an *Apps & features* entry.
- **Untick** an installed app and apply to remove it, undoing its integration first.
- **Restore points**: before any change it creates a System Restore point (turning System Restore
  on for the system drive if it is off). The points are recorded in
  `%ProgramFiles%\Rustify My Windows\state.ini`, and **Undo with System Restore…** uninstalls
  everything and rolls Windows back to the point made before the first install.

Only the steps that need administrator rights run elevated (one UAC prompt per change). Per-user
settings are made by the unelevated process, so they go to the signed-in account.

```
rustify-my-windows.exe                      choose apps in a window
rustify-my-windows.exe --uninstall-ui       the same window, every app unticked (Apps & features uses this)
rustify-my-windows.exe --list               apps, versions and what is installed
rustify-my-windows.exe --install <ids|all>  install or update, e.g. --install rusty-taskmanager
rustify-my-windows.exe --uninstall <ids|all>
    --no-restore-point                      skip the restore point
```

## Building

Windows, MSVC toolchain.

```
git clone --recurse-submodules https://github.com/joaquincabrerasimoes/RustifyMyWindows.git
cd RustifyMyWindows
.\build.ps1          # builds every app in release, then the installer -> dist\rustify-my-windows.exe
.\build.ps1 -Test    # and runs every project's tests
```

The installer embeds each app's `target\release` executable at build time (see
`installer/build.rs`); an app that has not been built is left out with a build warning and shows
as *Not in this build*. `RMW_PAYLOAD_DIR=<folder>` takes the executables from one folder instead.

## Adding a program

1. `git submodule add https://github.com/<owner>/<repo>.git apps/<id>`
2. Add an entry to `installer/src/apps.rs` (name, exe, description, and the arguments the
   installer runs to integrate and un-integrate it, elevated or as the user).
3. Give the app non-interactive `--install` / `--uninstall` style flags if it changes Windows
   settings, so that removing it leaves nothing behind.

## Updating the submodules

```
git submodule update --remote --merge
git commit -am "Update apps"
```
