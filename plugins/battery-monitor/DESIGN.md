# Battery Monitor: design

The batteries of wireless devices (mice, keyboards, headsets, controllers, earbuds, phones) as icons and panels on Rusty
Explorer's taskbar. A rewrite in Rust of an older C++ program of the same author, WDBM. An exe plugin (`id=battery-monitor`),
no crates, like everything in this repository; `plugins/onedrive-sync` and `plugins/voicemeeter` are the models to follow,
`docs/plugins.md` the protocol.

## What the user sees

- **Icons on the taskbar, as many as the user adds** in the config screen. Each has its own look and is one of:
  - **All devices**: one icon (shows the lowest battery, or a chosen device) whose panel lists every device.
  - **One device**: the symbol of its type and its battery; the panel has that device with its details.
    It can have the battery of a second device too (`Icon::second`), such as the spare one of a headset.
- **The config screen**, a window of the plugin itself (`shared/gui.rs`):
  - *Devices*: every device seen, with type, connection, level, charging, last time read; rename, hide, change its type, choose
    whether to warn and at which level.
  - *Icons*: the list of icons with add, remove and order; for each, which device or all, the style, the colors (automatic by
    level, the brand's, the accent color, or picked), whether to show the number, whether to hide it while the device is off,
    on which displays (all, or the chosen ones);
    with a live preview.
  - *General*: how often to read, warnings (low, critical, full), what is shown for a device that sleeps.
  It opens from the link "Settings" of every panel and from a button setting in `plugin.ini` (`key=configure`).
- Warnings through `Host::toast`.

## Contract with Rusty Explorer (written on the other side by somebody else: use it exactly like this)

- Capabilities: one entry in `panels` for each icon: `{"id", "title", "glyph", "place": "taskbar", "pinnable": true, "gauge": {..}}`.
  Up to 32. Ids are stable (`all`, `i3`...), never made from serial numbers. Send `capabilities` again when icons change, and
  `panel.icon` `{"panel", "gauge", "tip"}` when only a level did.
- `gauge`, on the icon and also on an item (row) of a panel, where it is drawn at the right:
  | Key | |
  |---|---|
  | `style` | `bar` (the symbol, the number, a thin bar under the number), `battery` (an outlined battery filled up to the level, the number and the bolt inside), `outline` (the symbol and a battery without the number), `inside` (the symbol and a battery with the number), `ring` (a ring around the symbol), `text` (symbol and number) |
  | `upright` | bool: the battery stands up |
  | `value` | 0 to 1; missing: unknown, drawn empty |
  | `text` | `"30%"`, or empty for none |
  | `charging` | bool: the bolt |
  | `glyph` | code point in Segoe Fluent Icons of the type of device |
  | `color` | `#RRGGBB` of the filling; missing: the color of the text |
  | `glyph_color` | the same for the symbol; missing: the color of the text |
  | `dim` | asleep or an old reading: drawn paler |
  | `second` | another gauge: a second battery under the first, or beside it when they stand up |
- `initialize` has `role`: only the copy with `"shell"` reads devices and has the window. Any other answers without panels and
  opens no device.
- Clicking "Settings" lets the plugin come to the front; `SetForegroundWindow` works then.

## The drivers

- `src/drivers/<name>.rs` for each `referenceMaterial/WDBM/src/drivers/<name>.cpp` (with its headers), same name, one
  `pub fn poll(ctx: &mut PollContext)` for each `Poll...`; `src/devices.rs` calls them **in the order of the original
  `devices.cpp`**, whose comments say why: keep them. `src/hid.rs` is the HID layer.
- **Every device of the original has to be there.** `PORTING.md` has a row for every file in `drivers/` and every `Poll...` in
  `devices.cpp`: the devices, the state (done / partly: what is missing / not needed: why). No stub may be called done, and
  nothing may be dropped in silence.
- Protocols are copied, not improved: the same bytes, collections, waits, checks and limits. **Only the read-only queries of the
  original are ever sent**; a wrong write can change or break somebody's device. Where a value isn't clear, say so in PORTING.md.
- Keep the credits: a driver whose original names a source (project, license, URL) keeps it in its header, and `CREDITS.md` lists
  each with its license.
- Lengths from a device are never trusted: use `get(..)`, no indexing that can panic. A driver that panics must not take the
  others down (`catch_unwind` around each, the release profile unwinds).
- A process of its own reads the devices (`reader.rs`), as a crash or a call that never returns can't be caught in ours. A step
  that ends it, or says nothing for 90 s, is left out until the next start. A device that doesn't answer only costs its own timeout.
- The detailed log (`trace.rs`, the setting `verbose`): what became of every device of the PC, and why. `hid.rs` notes what the
  drivers do, so they need nothing for it; one that reads in another way can say it with `trace::other`. Of an answer only its
  report number and length are written, never what is in it.
- A device that only says one of a few levels sets `coarse`, with its word in `level_text` and a number that stands for it in
  `percent`: the user chooses which is shown (`rough_number`), and is told that it isn't exact. Never `coarse` for other words
  ("Charging", "Wired").
- DLLs that may be missing on a stripped-down Windows (Bluetooth, WinRT, XInput) are loaded at run time and never required.
- No program is started except HeadsetControl, only by full path from Program Files, as the original's option.
- Private: serial numbers, Bluetooth addresses, names of phones, and everything in Phone Link's files except the battery. Never in
  a log, an id or an error.

## Not taken over

The updater, start with Windows, Linux, media and volume controls, muting, the game overlay, hotkeys, the greeting, Christmas
decorations, translations: Rusty Explorer has its own or doesn't want them.
