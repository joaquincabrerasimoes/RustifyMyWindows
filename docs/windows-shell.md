# Living without Windows Explorer

What Windows still does by itself when Rusty Explorer is the shell, how we handle each part, how other projects do it,
and what could replace the separate workarounds. Research of 31 December 2026, for a future version: nothing under
"What could change" is decided or built.

How sure each thing is:

- **Measured**: seen on a PC (Windows 11, build 26200.9974).
- **Read**: from the code or the notes of a project. None of the other projects was run.
- **Idea**: not tried by anybody we know of.

## The problem

Replacing `explorer.exe` removes the taskbar, the desktop and the file manager, but not all of Windows' shell:

- Packaged apps (Settings, the Store, Calculator) only finish starting when something hosts the *immersive shell*. Without
  Explorer that is `ShellAppRuntime.exe`, which only newer versions of Windows 11 have. Windows 10 has none.
- That host brings more than we ask for: Microsoft's Start on the Windows key, window snapping with its own bar of
  layouts, and the ownership of the shell window (`GetShellWindow`).
- Windows starts other parts by itself: `ShellExperienceHost.exe` shows the pop-ups of notifications,
  `StartMenuExperienceHost.exe` is Start, `SearchHost.exe` is its search.

So the workarounds have one cause: we need the host, and can't choose which parts of it run. Without it, Settings and
Store apps don't start.

Microsoft's supported way to replace the shell, [Shell Launcher](https://learn.microsoft.com/windows/configuration/shell-launcher),
is for the Enterprise, Education and IoT Enterprise editions, not for Pro, and is made for kiosks.

## What we do today

| Part of Windows | What it does to us | Our answer | Where |
|---|---|---|---|
| `ShellAppRuntime.exe` | Needed by packaged apps | Started before our desktop, its window hidden, started again up to 5 times | `apphost.rs` |
| The same | Would run the sign-in programs again | Explorer's own marks of the session are written first | `apphost.rs` |
| Microsoft's Start | Opens on a lone press of the Windows key | The release of the key is masked with a key that means nothing (`0xE8`) | `ll_keyboard` in `shell.rs` |
| Windows' snapping | Fights with ours while a window is dragged | `SPI_SETWINARRANGING` is off only during the drag | `snap.rs` |
| Pop-ups of notifications | Each would be shown twice | Its window is looked for every 30 ms and hidden | `hide_popups` in `wpn.rs` |
| Sound of notifications | Each was heard twice (measured) | Ours isn't played when Windows' window is there | `windows_plays` in `wpn.rs` |
| Notifications of apps | Only Windows gets them | Read from its database, never written | `wpn.rs` |
| `Progman` of the host | Wallpaper programs find it instead of our desktop | `TaskbarCreated` is sent again | `announce` in `shell.rs` |
| Minimized windows | Would be small title bars on the desktop | `ARW_HIDE` | `shell.rs` |
| Sign-in | Windows waits for the shell to be ready | `ShellReadyEvent` | `shell.rs` |
| Volume keys | Nobody takes them | `HSHELL_APPCOMMAND` | `volume_key` in `taskbar.rs` |

## What other projects do

| Project | Licence | Version read |
|---|---|---|
| [WinRust](https://github.com/HuhDept/WinRust) | Apache-2.0 | `aa7dc01` |
| [smooth-desktop](https://github.com/laroping/smooth-desktop) | GPL-3.0 | `da53188` |
| [rustyfiles](https://github.com/gelenmedya/rustyfiles) | MIT | `ef0aaf4` |
| [ManagedShell](https://github.com/cairoshell/ManagedShell) | Apache-2.0 | `f2b3e92` |
| [Cairo](https://github.com/cairoshell/cairoshell) | Apache-2.0 | `63a5a33` |
| [Seelen UI](https://github.com/eythaann/Seelen-UI) | AGPL-3.0 | `009ba72` |

The first three were read in the parts about the shell; the other three only in a few files. **Take ideas, not code**: the
GPL and AGPL ones would bring their licence with the code, and the others ask for their notices to be kept.

None has a complete solution. WinRust, smooth-desktop and rustyfiles start `ShellAppRuntime.exe` too, and work around the
same things (read):

- **Host.** WinRust starts it with the user's normal rights, never elevated: an elevated one breaks the start of
  packaged apps. rustyfiles hides its desktop window, as we do, and warns before the switch on a Windows without it.
- **Start.** WinRust can block `StartMenuExperienceHost.exe` and other parts, as an option. The registry value that stops
  normal programs (`Debugger` in Image File Execution Options) is ignored for packaged ones, so it also ends the process
  when a window of it appears. It waits longer each time (2, 5, 15, 60 s) and gives up after 5 times in 5 minutes, because
  Windows may start it again and again.
- **Notifications.** By default WinRust shows none of its own when Windows' can appear. rustyfiles moves Windows' pop-ups
  to sit above its dock, and hears of them through a WinEvent hook instead of looking all the time.
- **`explorer.exe`.** In its permanent mode smooth-desktop takes the place of `explorer.exe` and `taskmgr.exe` in the
  registry, so a program that runs `explorer.exe /select,...` gets its file manager.
- **Way back.** smooth-desktop starts from a copy in a folder only administrators can change, and gives Explorer back
  when left Shift + left Ctrl are held at sign-in, when its bar doesn't come up within a minute, from a script, or when its
  file is gone.
- **Virtual desktops.** They are part of Explorer. smooth-desktop doesn't have them in its permanent mode, and WinRust's
  use Explorer's shortcuts.
- **File operations.** rustyfiles found that the shell's copy engine (`IFileOperation`) can hang without Explorer.
  We only use it in `ctxmenu.rs`: worth checking.

WinRust's `docs/agents/windows-internals-and-hdd.md` and rustyfiles' `docs/design/shell-gaps.md` are the best notes to
read again before any of this is built.

## What could change

In the order it seems worth doing. The number is only a name.

### 1. One owner for what Windows leaves running

A module that knows every part (the host, Start, the pop-ups, their sound, snapping), its state, and what we want of it.
Today that is spread over `apphost.rs`, `wpn.rs`, `snap.rs` and `shell.rs`. It would have one place to start, watch and
give back each part, one line in the log for each, and one place to change when an update of Windows does.
It doesn't remove the workarounds: it makes them easy to see and to fix. **Risk: low.**

### 2. Hear of windows instead of looking for them

A `SetWinEventHook` limited to the process of `ShellExperienceHost.exe`, in place of the look every 30 ms.
Our notes say that Windows tells nobody when it shows that window again; rustyfiles relies on hearing of it.
Test that first, and keep the look as a fallback. **Risk: low.**

### 3. Keep Microsoft's Start closed

As an option, off at first: end `StartMenuExperienceHost.exe` when it appears, with growing waits and a limit. It used about
215 MB on the PC where it was measured. To find out: whether Windows keeps starting it, and whether anything else needs it.
Everything must be given back when Rusty Explorer ends or is uninstalled. **Risk: medium.**

### 4. A rescue key at sign-in

Hold keys while signing in to get Windows Explorer. `guard.rs` already does it after 5 crashes in a row, but not for a shell
that runs and can't be used. **Risk: low.**

### 5. Take the place of `explorer.exe` for other programs

So that "Show in folder" of any program opens our file manager. The hardest one: our way back starts `explorer.exe` too
(`guard.rs`, `restore_explorer`), so the redirect must never catch that, nor stay behind when we crash or are
uninstalled. **Risk: high. Only when the others are stable.**

### Smaller gaps

- **Play/pause, next and previous keys** when the player isn't in front: `volume_key` only takes the volume, and no other
  code for them was found. Not tried.
- **Virtual desktops**: nobody has them without Explorer. Windows' own may be usable from a host of ours ([shell/](shell/README.md)).
- **Windows 10**: no host, so no Settings or Store apps. We say so when one doesn't start; it could be said before the switch.

## Replacing the rest

What was found in Windows' machine code, what could be replaced and in which order: [shell/README.md](shell/README.md).

## Before building any of it

- Try it in the virtual machine, never on the PC in use: a mistake here can leave somebody without a shell.
- Each part needs a way back that works after a crash and without Rusty Explorer.
- Check on Windows 10, on Windows 11 with the host, and on tiny11.
- Nothing may depend on the text or the language of Windows.
- Don't change settings of Windows that stay behind if we are ended suddenly.
