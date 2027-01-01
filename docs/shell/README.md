# A shell without Microsoft's

What is needed to replace the rest of Windows' shell: what was read in the machine code of Windows 11 (26200.9974, and 26300 in
the virtual machine), and what came out of trying it. What Rusty Explorer does around Windows is in
[windows-shell.md](../windows-shell.md).

## Where it stands

**Rusty Explorer is the shell**: taskbar, Start, desktop, notifications, snapping, shortcuts. Behind it there was still one
program of Microsoft's, `ShellAppRuntime.exe`, which hosts Windows' modern apps (Settings, the Store). **Rusty Shell**
(`apps/Rusty Shell`, experimental, chosen in the installer) takes its place. Rusty Explorer works with both, and goes back to
Microsoft's when ours can't start (another build of Windows) or ends three times (`apphost.rs`).

| What | State | Document |
|---|---|---|
| Settings and other packaged apps: start, window, close | in Rusty Shell | [1](1-app-host.md), [5](5-activation.md), [6](6-app-windows.md) |
| What apps ask of the shell (the broker) | in Rusty Shell, registered; little was seen asking | [15](15-broker.md), [17](17-services.md), [18](18-services.md) |
| Alt+Tab, Win+Tab, virtual desktops, layouts on the maximize button | in Rusty Shell; Rusty Explorer has an Alt+Tab and Win+Tab of its own without it | [2](2-windows.md), [7](7-window-manager.md) |
| Clipboard history (Win+V) | in both | [19](19-clipboard.md) |
| Emoji (Win+.) and dictation (Win+H) | our own, in Rusty Explorer | [8](8-input.md) |
| Packaged apps that were open when Rusty Shell crashed | they get a window again and take clicks, but don't follow its size until they are opened again; they refuse a size set from outside | [6](6-app-windows.md) |
| Notifications straight from the service, instead of reading the database | tried alone, not used | [3](3-notifications.md), [9](9-toasts.md) |
| Volume and brightness display | in Rusty Explorer | [10](10-system-ui.md) |
| Casting, other system windows | written, not used | [10](10-system-ui.md), [16](16-others.md), [20](20-cast-and-dialogs.md) |
| Store apps opened again at sign-in, touch and pen | read, not written | [21](21-apps-touch-desktops.md) |
| Screen readers | taskbar and Start | [accessibility](../accessibility.md) |
| Dialogs of packaged apps (share, pick an app) | written, not used | [14](14-dialogs.md) |
| The desktop for other programs, and signing in | partly in Rusty Explorer | [4](4-session.md), [11](11-duties.md) |
| Rights, and what stays Windows' | | [13](13-rights.md) |
| Making everything faster | ideas, some measured | [12](12-speed.md) |

The documents are notes of the reading, in the order it was done. Where one contradicts this page or the code, the code is
right. Each part can be tried alone in a virtual machine (`rusty-shell <part>`; without more it only prints what it finds).

## Learned by trying

- The right to change other programs' windows is a number, given once to the process with the shell window; functions 2509 and
  2510 of user32 take it, the second one by value, and each thread turns it on for itself.
- An app only keeps running while the lifecycle manager is told that its window can be seen. Without that its window stays
  in the color of its splash screen.
- The object that places a frame has to be free-threaded and marshal itself, or the frame host refuses it.
- The notice of the Win+arrow keys comes in the middle of other calls: only post a message there.
- What apps ask and their frames must be answered by the same process.
- Starting an app by its address (`shell:AppsFolder\..`, also as administrator) asks the shell for a switching service, `{9C33C4AB-BC91-4A79-BF47-7C90CEBC3AA3}`; without it the start ends with "Not implemented". `switching.rs` answers the one call that is used, and passes on the wish for administrator rights.
- The layouts on the maximize button are Rusty Explorer's (`snap.rs`): Rusty Shell only passes on what Windows tells it about the pointer, as Windows tells the shell window alone.

## What stays Windows'

- The layers above all windows: the lock screen, the secure desktop, the bands of Windows' own shell.
- The parts that host an app's window and its life are system DLLs; Rusty Shell tells them what to do.
- All of it is private and changes with Windows: Rusty Shell refuses a build that wasn't compared (`known_build`), so each big
  update needs work before it is used there.
