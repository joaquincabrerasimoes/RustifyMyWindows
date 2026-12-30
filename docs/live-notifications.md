# Live notifications

A live notification is a card that stays on the screen while something is going on: a build, a download, a timer, a
recording. It changes with it, and goes when it ends or the user dismisses it. For something that has happened and is
over, use a normal notification.

Rusty Explorer draws the cards, all alike. The user chooses where they appear, can drag each one anywhere, and can turn
off the ones of an app (Control Panel > Rustify My Windows > Notifications).

## A card

```json
{
  "id": "build",
  "title": "Building my project",
  "text": "Step 3 of 8",
  "value": "42%",
  "progress": 0.42,
  "glyph": "E90F",
  "buttons": [{"id": "stop", "label": "Stop"}]
}
```

Only `title` is needed.

| Key | What |
|---|---|
| `id` | showing one with the same id changes it |
| `kind` | cards of one kind share the place the user gave one of them. Without it, the `id`. Set it when each id is new, such as a job number |
| `title`, `text` | one line, and up to two |
| `value` | large, at the right: a few characters |
| `until` | counts down these seconds, instead of `value`. The card goes shortly after 0 |
| `since` | counts up from these seconds, instead of `value`. Rusty Explorer does the counting: don't send it every second |
| `progress` | a bar, 0 to 1 |
| `busy` | `true`: a bar for when nobody knows how long it takes |
| `glyph` | a Segoe Fluent Icons code point |
| `picture` | instead of the glyph: a PNG or JPEG as `data:image/png;base64,...`. `round` makes it a circle |
| `color` | of the icon and the bar, `#RRGGBB` |
| `buttons` | up to three, each with `id` and `label` |
| `open` | a web page that a click on the card opens |
| `minutes` | it goes by itself after these, unless it is shown again |
| `app` | other programs: the name the user sees |

Send all of the card each time, and only when something the user can see has changed. A sender can have 8 at a time.

What the user does comes back as an event: `{"id", "event"}` with `click`, `button` (and `button`, its id) or `dismiss`. A
dismissed card isn't shown again until you end it, so nothing has to be done about it.

A card goes by itself when the plugin, or the window that showed it, is gone.

## From a plugin

`live.show` with the card, `live.end` with `{"id"}`, and the events arrive as the notification `live.event`. In Rust,
[`plugins/sdk/live.rs`](../plugins/sdk/live.rs):

```rust
host.live(Live::new("build", "Building").text("Step 3 of 8").progress(0.42).button("stop", "Stop"));
host.live_end("build");
```

## From a program

Send `WM_COPYDATA` to the window of class `RustyExplorer_Ipc` with the title `Rusty Explorer Shell`. If it isn't there, Rusty
Explorer isn't the desktop.

- `wParam`: a window of yours that hears the events, or 0. The card goes when this window is destroyed.
- `dwData`: `0xB5E4`.
- `lpData`: UTF-16 text, `{"show": {...the card...}}` or `{"end": "build"}`.

It answers 1 when it understood. Events come to your window as `WM_COPYDATA` with the same `dwData`. In Rust,
[`shared/live.rs`](../shared/live.rs) does all this; Rusty Camera uses it.

```c
wchar_t *text = L"{\"show\": {\"id\": \"build\", \"app\": \"My builder\", \"title\": \"Building\", \"busy\": true}}";
COPYDATASTRUCT d = { 0xB5E4, (DWORD)((wcslen(text) + 1) * sizeof(wchar_t)), text };
HWND shell = FindWindowW(L"RustyExplorer_Ipc", L"Rusty Explorer Shell");
SendMessageTimeoutW(shell, WM_COPYDATA, (WPARAM)my_window, (LPARAM)&d, SMTO_ABORTIFHUNG, 2000, NULL);
```

## From a script

```
rusty-explorer.exe --live build.json
```

The file has the same text, in UTF-8 (`{"show": ...}` or `{"end": ..., "app": ...}`). Such a card has no events, so give it
`minutes`: without it, it goes after 8 hours. `app` is part of its identity: ending one needs the same.

`rusty-explorer.exe --live-shot <folder> [card.json]` draws cards to PNGs.
