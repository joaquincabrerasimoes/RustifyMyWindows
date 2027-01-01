# Screen readers and the windows we draw

Windows describes its own controls to screen readers (Narrator, NVDA) and to voice control by itself. Our windows are drawn by
hand, so without help they are empty rectangles. `apps/Rusty Explorer/src/reader.rs` gives Windows the missing list, through
UI Automation ([Microsoft's overview](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-providersoverview)).

## How it works

- The window answers `WM_GETOBJECT` (`reader::wants`, `reader::get_object`) with its places: name, role, rectangle, state.
  They are the same ones its last painting left to click. Nothing is made until somebody asks (`reader::requested`).
- From then on it calls `reader::update` each time it paints. That tells the reader when the list changed, and when the keyboard
  moved to another place (`focused`).
- What the reader presses or moves to comes back as a posted `WM_INVOKE` or `WM_SELECT` with the key of the place. The key is made
  of what it is (`reader::key`), never of its number in the list: what closed meanwhile answers "gone", and nobody presses the
  one that took its place.
- `reader::forget` at `WM_DESTROY`.
- Names are titles of windows, apps and files: they never go to the log.

## What is connected

| Window | State |
|---|---|
| Taskbar | Start, the apps, the icons beside the clock. Win+T and Win+B move through them |
| Start | the apps, pins and results, and the buttons at the bottom. Its search box is a control of Windows, which has no name yet |
| Quick Settings, volume, network | missing: switches, sliders (`RangeValue`) and lists |
| Notifications and calendar | missing |
| Control Panel | missing: `Pen` (`cpanel/mod.rs`) knows the title and the value of each row it draws |
| File manager | missing: tabs, path, and the files (only those that can be seen) |
| The small apps (`shared/gui.rs`) | missing: each has its `hits` |

It was only tried with a test that asks as a screen reader does. Narrator and NVDA have to be tried in a virtual machine.
