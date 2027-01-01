# Writing plugins for Rusty Explorer

Rusty Explorer keeps features that not everyone uses out of the explorer itself, in plugins. A
plugin can:

- add items to the file manager's **sidebar** (cloud drives, mirrored folders, ...),
- add a **column** to the file list for folders it knows (sync status, tags, ...),
- provide **calendars** for the clock flyout, both ways: events from a service show up, and events
  the user adds, changes or deletes there go back to it,
- have **settings**, including encrypted secrets and buttons such as *Sign in*.

The official plugins live in [`plugins/`](../plugins). They are good starting points:

| Plugin | Kind | Shows |
|---|---|---|
| [`onedrive`](../plugins/onedrive) | DLL | sidebar, Status column (Cloud Files API), for Microsoft's OneDrive app |
| [`onedrive-sync`](../plugins/onedrive-sync) | exe | background sync without that app (Microsoft Graph, OAuth, online-only files), sidebar, Status column |
| [`google-drive`](../plugins/google-drive) | exe | sidebar, Status column (Drive's icon overlays) |
| [`google-calendar`](../plugins/google-calendar) | exe | calendars (Google Calendar API, OAuth) |
| [`microsoft-calendar`](../plugins/microsoft-calendar) | exe | calendars (Microsoft Graph, OAuth) |
| [`voicemeeter`](../plugins/voicemeeter) | exe | a panel: a tab of the volume panel, or its own on the taskbar |
| [`phone-link`](../plugins/phone-link) | exe | a pinnable panel with pictures and rows to click |
| [`battery-monitor`](../plugins/battery-monitor) | exe | several panels, each with a gauge as its icon, and a window of its own for its settings |
| [`widgets`](../plugins/widgets) | exe | widgets: small windows on the screen that it draws itself |
| [`spotify`](../plugins/spotify) | exe | a player drawn inside the taskbar, in its panel and as a widget (Windows' media sessions) |
| [`logitech`](../plugins/logitech), [`aula`](../plugins/aula), [`steelseries`](../plugins/steelseries), [`focusrite`](../plugins/focusrite) | exe | a panel each, that reads and changes a mouse or a camera, a keyboard, a headset and an audio interface (`plugins/sdk/gear.rs`) |

## Contents

1. [A plugin is a folder](#a-plugin-is-a-folder)
2. [Exe or DLL](#exe-or-dll)
3. [plugin.ini](#pluginini)
4. [Messages](#messages)
5. [Starting up](#starting-up)
6. [Sidebar](#sidebar)
7. [Columns](#columns)
8. [Calendars](#calendars)
9. [Panels](#panels)
10. [Asking Rusty Explorer for things](#asking-rusty-explorer-for-things)
11. [The exe transport](#the-exe-transport)
12. [The DLL transport](#the-dll-transport)
13. [The Rust SDK](#the-rust-sdk)
14. [Crashes and safe mode](#crashes-and-safe-mode)
15. [Testing a plugin](#testing-a-plugin)
16. [Publishing](#publishing)
17. [OAuth client IDs](#oauth-client-ids)

## A plugin is a folder

```
my-plugin\
  plugin.ini          what the plugin is: name, kind, entry file, settings
  my-plugin.exe       the entry file (or my-plugin.dll)
  ...                 anything else it needs
```

Rusty Explorer looks for plugin folders in:

| Folder | What goes there |
|---|---|
| `<rusty-explorer.exe folder>\plugins\` | the official plugins, put there by the installer. On unless the user turns them off. |
| `%LOCALAPPDATA%\RustyExplorer\plugins\` | plugins of other repositories, installed from the [Store](#publishing) and on at once, or copied there by hand and off until the user turns them on. |
| `%RE_PLUGINS_DIR%` | development: point it at your build folder. |

When the same `id` is found more than once, the newest `version` wins.

Each plugin also gets a data folder of its own, `%LOCALAPPDATA%\RustyExplorer\plugin-data\<id>\`
(given as `data_dir` in `initialize`). Write there, not to the plugin folder, which may be under
Program Files.

## Exe or DLL

You choose, with `kind=` in plugin.ini:

| | **exe** | **dll** |
|---|---|---|
| Runs | in its own process | inside Rusty Explorer |
| Language | anything that reads stdin and writes stdout | anything that exports C functions (Rust, C, C++, Zig, ...) |
| A crash | ends the plugin; Rusty Explorer carries on and logs it | takes Rusty Explorer down with it |
| A hang | Rusty Explorer stops waiting after a timeout | blocks the thread that called it |
| Speed | a process switch per message | a function call |
| Users see | nothing special | a warning before turning it on |

Prefer an **exe** unless the plugin answers many requests while the user waits (a column for
every folder they open, say). The OneDrive plugin is a DLL for that reason. A DLL that crashes is
turned off automatically: see [Crashes and safe mode](#crashes-and-safe-mode).

Plugins start when Rusty Explorer first needs them (the shell for calendars, file manager windows
for the sidebar and columns), and may run in more than one Rusty Explorer process at a time.
Don't assume you are alone: keep shared state in files under `data_dir`, or in secrets.

## plugin.ini

`guide=` adds a Learn more link to Store and Plugins. Use an `https://github.com/` address inside the same repository that published the plugin. Rusty Explorer checks the repository name before opening the address. Official plugins use the guides under [`docs/guide/`](guide/README.md).

```ini
[plugin]
id=my-plugin                 ; letters, digits, - and _. Also the release tag and folder name.
name=My Plugin
version=0.1.0                ; semver; 1.0.0-beta works too
author=Your Name
description=One or two sentences for Control Panel > Rustify My Windows > Plugins.
guide=https://github.com/your-name/your-repository/blob/main/docs/plugin.md
kind=exe                     ; exe or dll
entry=my-plugin.exe          ; a file in the plugin folder
files=codec.dll,data.bin     ; optional: its other files, for the Store
api=1                        ; plugin API version: 1
glyph=E753                   ; optional: a Segoe Fluent Icons code point for lists
provides=sidebar,columns     ; optional: what it may provide (sidebar, columns, calendar, panels, background)
multiple=yes                 ; optional, exe only: the user can add more accounts
schemes=ms-phone             ; optional: addresses of apps that open_url may open, besides web pages

[setting]                    ; one section per setting, in the order shown
key=column
label=Status column
type=toggle                  ; text, secret, toggle, choice, folder, button
default=1
help=One line shown under the label.

[setting]
key=mode
label=Mode
type=choice
choices=Fast|Careful
default=Fast

[setting]
key=sign_in
label=Sign in
type=button                  ; sends `action` with key=sign_in when clicked
```

`provides` lets Rusty Explorer leave the plugin stopped in processes that need none of these (a
calendar plugin isn't started for a file manager window). Without it, the plugin is started
wherever any of them is needed, and `initialize` says what it provides.

`background` is for plugins that work without being asked, such as a file sync: the shell starts
them a few seconds after it starts, and again if they end. Other processes may still start a copy
for the sidebar or a column, so let only one of them do the work (a named mutex, say).

`panels` is for plugins with a [panel](#panels): the shell keeps them running too, as their icon or
tab is always there. Do next to nothing while the panel is closed.

Settings types:

- `text`: a line of text.
- `secret`: stored encrypted for the Windows user (DPAPI) and shown as dots. Your plugin gets it
  decrypted, like the other settings.
- `toggle`: `1` or `0` in this file. In the `settings` you get it is `true` or `false`, and with `Host::setting` of the SDK it is `"1"` or `"0"`.
- `choice`: one of `choices`, separated by `|`.
- `folder`: a folder of the user, with a button to look for it. `suggest=` is the one to propose and
  `ask=` the key of a button: the first time it is clicked, Rusty Explorer asks for the folder before
  it sends the `action`. It doesn't take a whole drive, the user's profile or a folder of Windows, nor
  a folder that is the same as, inside of, or around the one of another account of the plugin.
- `button`: no value. Clicking it sends [`action`](#action) to the plugin and shows the message it
  answers.

### Several accounts

With `multiple=yes` the Plugins page has **Add another account**. Each account is a copy of the plugin
with an id of its own (`my-plugin`, `my-plugin~2`, ...): its own process, settings, secrets, `data_dir`,
calendars and switch. You only have to:

- give everything that is shared by name in Windows (mutexes, pipes) a different name for each: the
  last part of `data_dir` is the id,
- have a setting with the key `account` and set it to who signed in, with `settings.set`. Rusty Explorer
  shows it next to the calendars, sidebar items and notifications of that account. It answers an error
  when that account is already signed in in another copy: sign out again and give that error to the user
  (`oauth::signed_in_as` in the SDK does),
- let the user choose an account when signing in (`prompt=select_account`).

`client_id` and `client_secret` settings are copied to an account when it is added.

## Messages

Rusty Explorer and a plugin talk in [JSON-RPC 2.0](https://www.jsonrpc.org/specification)
messages, the same ones for both kinds of plugins. Only the transport differs.

- A **request** has an `id` and gets exactly one answer, with either `result` or `error`.
- A **notification** has no `id` and gets no answer.
- Both sides send requests. Answer them in any order; the `id` matches answers to requests.
- An error is `{"code": -32000, "message": "Something the user can read"}`. The message may be
  shown to the user, so write it for them.

```json
{"jsonrpc":"2.0","id":7,"method":"sidebar.items","params":{}}
{"jsonrpc":"2.0","id":7,"result":{"items":[]}}
{"jsonrpc":"2.0","method":"status","params":{"text":"Signed in as ada@example.com"}}
```

### Rusty Explorer to the plugin

| Method | Kind | Timeout | Params | Result |
|---|---|---|---|---|
| `initialize` | request | 20 s | see [Starting up](#starting-up) | `{capabilities}` |
| `settings.changed` | notification | | `{settings}` | |
| `shutdown` | notification | | | |
| `action` | request | 5 min | `{key}` | `{message}` |
| `sidebar.items` | request | 5 s | `{}` | `{items}` |
| `columns.values` | request | 10 s | `{column, folder, names}` | `{values}` |
| `calendar.calendars` | request | 60 s | `{}` | `{calendars}` |
| `calendar.events` | request | 2 min | `{calendar, from, to, sync_token}` | `{events, sync_token, full}` |
| `calendar.create` | request | 60 s | `{calendar, event}` | `{event}` |
| `calendar.update` | request | 60 s | `{calendar, event}` | `{event}` |
| `calendar.delete` | request | 60 s | `{calendar, id}` | anything |
| `calendar.details` | request | 60 s | `{calendar, event}` | `{notes_html, attachments, people, join_url, web_url}` |
| `calendar.attachment` | request | 10 min | `{calendar, event, id, path}` | anything, once the file is written to `path` |
| `calendar.attach` | request | 15 min | `{calendar, event, path, name, cid}` or `{calendar, event, url, name}` | anything |
| `calendar.detach` | request | 15 min | `{calendar, event, id}` | anything |
| `panel.open` | notification | | `{panel, place}`: see [Panels](#panels) | |
| `panel.close` | notification | | `{panel}` | |
| `panel.event` | notification | | `{panel, item, event, value}` | |

Answer methods you don't know with an error.

### The plugin to Rusty Explorer

| Method | Kind | Params | Result |
|---|---|---|---|
| `log` | notification | `{level, message}` (`error`, `warn`, `info`, `debug`, `trace`) | |
| `status` | notification | `{text}`: the line under the plugin in Control Panel > Rustify My Windows > Plugins | |
| `notify` | notification | `{title, message, open}`: a notification; `open` (optional) is a path or URL opened on click | |
| `capabilities` | notification | `{capabilities}`: replaces what `initialize` answered | |
| `refresh` | notification | `{what: ["sidebar", "columns", "calendar"]}` | |
| `panel.update` | notification | `{panel, content}`: what is in a panel | |
| `panel.levels` | notification | `{panel, levels}`: its meters | |
| `panel.icon` | notification | `{panel, glyph, tip, gauge, canvas}`: its icon on the taskbar | |
| `live.show` | notification | a [live notification](live-notifications.md): shows it, or changes the one with its `id` | |
| `live.end` | notification | `{id}` | |
| `secret.get` | request | `{key}` | the string, or `null` |
| `secret.set` | request | `{key, value}` (`null` forgets it) | `null` |
| `settings.set` | request | `{key, value}`: one of the plugin's own settings | `null`, or an error for an `account` that is already signed in |
| `open_url` | request | `{url}`: `http://`, `https://`, or one of the `schemes` in plugin.ini | `null` |
| `open_path` | request | `{path}`: a full path. A folder opens in the file manager, a file is shown in its folder (it isn't run) | `null` |
| `open_settings` | request | `{}`: shows Control Panel > Rustify My Windows > Plugins | `null` |

## Starting up

The first message is `initialize`:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "api": 1,
  "host": "Rusty Explorer",
  "host_version": "0.3.0-alpha",
  "role": "shell",
  "language": "es",
  "plugin_dir": "C:\\Program Files\\Rustify My Windows\\Rusty Explorer\\plugins\\my-plugin",
  "data_dir": "C:\\Users\\ada\\AppData\\Local\\RustyExplorer\\plugin-data\\my-plugin",
  "settings": {"column": "1", "mode": "Fast"}
}}
```

`language` is the one of Rusty Explorer (`en`, `es`, `pt`, `fr`, `de`, `it`, `zh`, or one somebody added): answer with texts in it if you can. When it is changed, your plugin is started again.

`role` is `shell` (the taskbar, desktop and clock flyout) or `files` (a file manager process).
Answer within 20 seconds with what the plugin provides:

```json
{"jsonrpc":"2.0","id":1,"result":{"capabilities":{
  "sidebar": true,
  "columns": [{"id": "status", "title": "Status", "roots": ["C:\\Users\\ada\\OneDrive"]}],
  "calendar": true
}}}
```

Leave out what you don't provide. Do slow work (network, scanning disks) after answering, then
send `capabilities` and `refresh` when you know more.

### action

Buttons in the plugin's settings send `action` with the setting's `key`. The answer's `message` is
shown to the user; an error is shown as an error. Rusty Explorer waits up to 5 minutes, long
enough for a sign-in in the browser.

```json
{"jsonrpc":"2.0","id":9,"method":"action","params":{"key":"sign_in"}}
{"jsonrpc":"2.0","id":9,"result":{"message":"Signed in as ada@example.com."}}
```

### settings.changed

Sent when the user changes a setting, with all of them: `{"settings": {...}}`. It is a
notification: reload what depends on them, and send `capabilities` or `refresh` if what you show
changed.

## Sidebar

`sidebar.items` answers the items to show in the **Cloud** section of the file manager's sidebar (the section appears once a plugin adds something):

```json
{"items": [
  {"label": "OneDrive - Personal", "path": "C:\\Users\\ada\\OneDrive", "icon": "my-plugin.exe", "glyph": "E753", "expandable": true, "dim": false}
]}
```

- `path`: the folder opened when the item is clicked.
- `icon`: a file with an icon (`.exe`, `.dll`, `.ico`): a full path, or one in the plugin's folder. Without it the item has the icon of the folder at `path`.
- `glyph`: a Segoe Fluent Icons code point, in hex, used when there is no icon.
- `expandable`: show the item's subfolders under it.
- `dim`: drawn faded (the service is not running, say).

Send `refresh` with `"sidebar"` when the items change.

## Columns

A column declared in `capabilities` appears in the file list for folders under one of its `roots`.
For each folder the user opens, Rusty Explorer asks for the values of
the files it shows:

```json
{"jsonrpc":"2.0","id":12,"method":"columns.values","params":{
  "column": "status", "folder": "C:\\Users\\ada\\OneDrive\\Docs", "names": ["a.docx", "Photos"]}}
{"jsonrpc":"2.0","id":12,"result":{"values":{
  "a.docx": {"text": "Available on this device", "glyph": "E73E", "tone": "ok"},
  "Photos": {"text": "Online-only", "glyph": "E753", "tone": "dim"}
}}}
```

`tone` colors the value: `ok`, `warn`, `error`, `accent` or `dim`. `glyph` is optional. Leave out
names you have nothing for. This request is on the user's path: answer quickly (one directory
listing, not one call per file), and within 10 seconds at most. Send `refresh` with `"columns"`
when values change.

## Calendars

Rusty Explorer keeps the user's events itself (`%APPDATA%\RustyExplorer\calendar.txt`) and syncs
them with plugins every 10 minutes, when the clock flyout opens, and when a plugin sends
`refresh` with `"calendar"`. A sync asks the plugin for its calendars, sends it the events the
user changed, then asks for the events of each calendar.

### calendar.calendars

```json
{"calendars": [
  {"id": "primary", "name": "Ada", "color": "#4285f4", "readonly": false}
]}
```

`id` is yours, and must stay the same between syncs (it can be the same in two accounts). A calendar missing from the answer is
forgotten with its events. Answer an **error** when you can't tell (offline, say): Rusty Explorer
then keeps what it has. Answer an **empty list** when the user signed out.

A calendar can also say what its events can have. All of it is optional:

| Field | Meaning |
|---|---|
| `tags` | `[{"name": "Work", "color": "#3b7fd9"}]`: the tags (or colors) the user can give to its events |
| `one_tag` | `true` when an event has one tag at most |
| `details` | `true` when you answer `calendar.details`: notes with format, attachments, guests |
| `attachments` | `"files"` or `"links"`: what `calendar.attach` takes |
| `pictures` | `true` when the notes can have pictures (they are attached first, with a `cid`) |
| `repeat` | `true` when its events can repeat (see "Events that repeat") |
| `birthdays` | `true` for a read-only calendar that takes birthdays: `calendar.create` then has `"birthday": true`, the name as `title` and the day of birth as `start` |

### calendar.new

With `"can_create": true` next to `"calendars"`, the user can make calendars in the account. The request has
`name`, `color` (`"#rrggbb"`) and `zone` (the time zone, `"Europe/Madrid"`). Answer the new calendar as
`calendar.calendars` lists it:

```json
{"calendar": {"id": "new-id", "name": "Gym", "color": "#13a10e", "readonly": false}}
```

### Events

```json
{
  "id": "abc123",
  "title": "Lunch",
  "start": "2026-12-07T15:30:00Z",
  "end": "2026-12-07T16:30:00Z",
  "all_day": false,
  "location": "Cafe",
  "notes": "Bring the book",
  "etag": "\"3\"",
  "updated": "2026-12-01T10:00:00Z",
  "deleted": false
}
```

- Times are UTC, `YYYY-MM-DDTHH:MM:SSZ`. All-day events use dates, `YYYY-MM-DD`, with an
  exclusive end: a one-day event on the 24th ends on the 25th.
- `id` is yours. `etag` and `updated` are optional; `etag` comes back to you in updates.
- A deleted event may carry only `id` and `"deleted": true`.
- Optional: `tags` (`["Work"]`), `color` (`"#rrggbb"`, instead of the calendar's) and `attachments`
  (`true` when it has any).
- `notes` is plain text. The format goes in `calendar.details`.
- `join_url` and `links` (`["https://..."]`), optional: where its meeting is joined, and the addresses in its notes, for the
  menu of the event. Without `links` they are looked for in `notes`.
- `series`: in a day of an event that repeats, your id of the whole series.

### Events that repeat

`calendar.events` gives each day of a series as an event of its own, with its own `id` and the `series` it is
of. Updating or deleting that `id` changes only that day. The whole series is asked with `calendar.details`
(its id as `event`), which has to answer it as `event`, with the rule in `repeat`.

A `calendar.create` or `calendar.update` of a whole series has:

```json
{
  "id": "series-id",
  "start": "2027-01-04T08:00:00Z", "end": "2027-01-04T09:00:00Z",
  "repeat": "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO;UNTIL=20270630",
  "repeat_until": "2027-06-30T21:59:59Z",
  "local": {"start": "2027-01-04T09:00:00", "end": "2027-01-04T10:00:00",
            "zone": "Europe/Madrid", "windows_zone": "Romance Standard Time"},
  "edited": ["when"]
}
```

- `repeat` is an iCalendar RRULE without its name. `UNTIL` is a date in the user's time zone;
  `repeat_until` is the end of that day in UTC.
- Use `local` for the times: a series stays at the same time of the clock when summer time comes or goes.
- In an update, send the times and the rule only when `edited` has `"when"`: sending them again usually
  undoes what was changed on single days. `"when"` with an empty `repeat` means that it doesn't repeat any more.
- After sending a series, Rusty Explorer asks for all the events again, with an empty `sync_token`.

### calendar.events

```json
{"calendar": "primary", "from": "2026-11-07T00:00:00Z", "to": "2027-06-07T00:00:00Z", "sync_token": ""}
```

Answer the events of the calendar between `from` and `to`, and a `sync_token` of your choosing:

```json
{"events": [...], "sync_token": "whatever-you-need", "full": true}
```

- `full: true`: these are all the events. Anything Rusty Explorer had that is not in the answer is
  removed (except changes it still has to send you).
- `full: false`: these are only the changes since the `sync_token` you gave last time, deletions
  included.

The next request carries your last `sync_token`. An empty one means "start over". If you don't do
incremental sync, ignore it and always answer `full: true`. The window moves with the date, so
make sure an incremental sync still covers it (the official plugins do a full listing twice a
day).

### calendar.create, calendar.update, calendar.delete

`create` and `update` get `{calendar, event}` and answer the event as the service has it now, so
its `id` (new for `create`) and `etag` are kept:

```json
{"event": {"id": "new-id-from-the-service", "title": "Lunch", ...}}
```

`delete` gets `{calendar, id}`. An event that is already gone is not an error. When a change
fails, Rusty Explorer tries again at the next sync.

In these two, `event` also has `notes_html` (the notes with format, or empty), `tags`, and `edited`: which
of `"notes"` and `"tags"` the user changed. In an `update`, leave alone what isn't in `edited`: the
service may have a format, or something else, that Rusty Explorer doesn't know about.

### calendar.details, calendar.attachment, calendar.attach, calendar.detach

`calendar.details` is asked when the user opens an event:

```json
{
  "notes_html": "<p>Bring the <b>book</b></p><img src=\"cid:pic1\">",
  "attachments": [
    {"id": "a1", "name": "Agenda.pdf", "size": 184320},
    {"id": "a2", "name": "pic1.png", "size": 9000, "inline": true, "cid": "pic1"},
    {"id": "a3", "name": "Plan", "url": "https://drive.google.com/..."}
  ],
  "people": [{"name": "Ada", "email": "ada@example.com", "answer": "accepted"}],
  "join_url": "https://...",
  "web_url": "https://...",
  "event": {"id": "abc123", "title": "Lunch", "repeat": "", ...}
}
```

- The notes keep bold, italic, underline, strikethrough, colors, headings, lists, links and pictures.
  Pictures are `cid:` (an attachment with that `cid`) or `data:`. Those on the web aren't loaded.
  Before saving over anything else (a table, say), Rusty Explorer asks the user.
- `calendar.attachment` writes a file to the `path` it's given.
- `calendar.attach` and `calendar.detach` come after the `create` or `update` of the event. One that
  fails is told to the user and isn't tried again.

## Panels

A plugin can add to the panels that slide out from under the taskbar, or have one of its own. You
say what is in it, Rusty Explorer draws it: it follows the theme and the display's scale, and the user
finds the same sliders and menus as in the others. Put `panels` in `provides`, and list them in the
capabilities:

```json
{"capabilities": {"panels": [{"id": "mixer", "title": "My mixer", "glyph": "E9E9", "tip": "My mixer", "place": "taskbar"}]}}
```

| `place` | Where it goes |
|---|---|
| `volume` | a tab of the volume panel |
| `network`, `battery`, `quick` | a card above that panel |
| `taskbar` | a panel of its own, with its icon beside the volume one (the user can drag it to another place). It is as wide as it needs |
| `widget` | on the screen all the time, without an icon or a header: see [Widgets](#widgets) |

Its picture is `glyph`, a Segoe Fluent Icons code point, or `icon`: a file of your plugin's folder with an icon in it,
such as your exe (`"icon": "my-plugin.exe"`), shown in its own colors. Draw it for 16 and 20 pixels too.
`"my-plugin.exe,1"` is the second icon of the file. With `"tint": true` only the shape of the icon counts: it is drawn in
the color of the text around it, as the glyphs are, so it fits a light and a dark taskbar.

With `"pinnable": true` a `taskbar` panel has a pin: pinned, it stays on the screen when it loses the focus, the user can drag
it anywhere, and it opens again with Rusty Explorer. It may be open all day then: update it only when something changes.

The user can drag any icon to the left of the hidden icons, or to the start of the taskbar, before the Start button (since
Rusty Explorer 0.10.0; you aren't told of that one). If your plugin has a setting for that, say where it is with
`"side": "left"` or `"right"`: dragging it to the other side then sends you `panel.side` (`{"panel", "side"}`), for you to
keep it and declare it that way from then on.

A `taskbar` icon is on the taskbar of every display. With `"displays": ["<path>", ...]` it is only on those (since Rusty
Explorer 0.8.1): the paths `EnumDisplayDevicesW` gives for a monitor with `EDD_GET_DEVICE_INTERFACE_NAME`, as
`shared/displays.rs` reads them. An empty list means all of them; while none of them is connected, the icon isn't shown.

A plugin can have 32 panels.

A `gauge` is a level, such as a battery. On a `taskbar` panel it is its icon, as wide as it needs; on an item it is at the
right of the row: `{"style": "bar", "value": 0.3, "text": "30%", "charging": false, "glyph": "E962", "color": "#22C55E"}`.

| Key | |
|---|---|
| `style` | `bar`: the symbol, the text and a thin bar under it. `battery`: a battery with the text inside. `outline`: the symbol and a battery without text. `inside`: the symbol and a battery with the text inside (since Rusty Explorer 0.8.1; before, it is drawn as `bar`). `ring`: around the symbol. `text`: the symbol and the text |
| `upright` | the battery of `battery`, `outline` and `inside` stands up; a `%` at the end of the text is left out (since Rusty Explorer 0.8.1) |
| `value` | 0 to 1. Without it, it isn't known: empty |
| `text` | 8 characters at most |
| `charging` | adds a bolt |
| `glyph` | the symbol, a Segoe Fluent Icons code point |
| `color`, `glyph_color` | `#RRGGBB` of the level and of the symbol. Without them, the color of the text |
| `dim` | paler: asleep, or an old reading |
| `second` | another `gauge`, drawn as a second battery under the first, or beside it when they stand up: only for `battery`, `outline` and `inside`. Its own `value`, `text`, `charging`, `color` and `dim` count, the rest is the one of the first (since Rusty Explorer 0.10.0; before, it is left out) |

Send `panel.icon` with another `gauge` when the level changes.

Instead of an icon, a `taskbar` panel can have a [drawing](#drawings) inside the taskbar, such as a small player (since Rusty
Explorer 0.9.0): send it as the `canvas` of `panel.icon`, and again when it changes. It is scaled to the height of the bar: draw it
48 high. A click on one of its `places` is a `click` with its `id`, and anywhere else opens the panel. It isn't shown on a
taskbar at the left or right of the screen, or without room for it: the icon is there then, so declare one. Send `panel.icon`
without `canvas` to go back to the icon, and send it again after `capabilities`, which forgets it.

Send `capabilities` again to add, move or remove one, such as when a setting changes. An empty list is
fine: leave the panel out while what it is for isn't installed.

`panel.open` comes each time it is opened: answer with `panel.update` at once (a panel of your own waits
1.5 seconds at most before it opens empty), and again whenever something changes, until `panel.close`.
Always send all of it:

```json
{"panel": "mixer", "content": {
  "title": "My mixer", "badge": "Connected", "layout": "columns",
  "sections": [{"title": "Inputs", "items": [{
    "id": "mic", "title": "Microphone", "sub": "Stereo", "glyph": "E720",
    "slider": {"value": -6, "min": -60, "max": 12, "step": 0.1, "default": 0, "unit": "dB", "curve": "audio"},
    "meter": true, "mute": false,
    "toggles": [{"id": "A1", "label": "A1", "on": true}],
    "menu": {"text": "USB microphone", "list": "inputs", "chosen": "usb"},
    "apps": ["Speakers"]
  }]}],
  "menus": {"inputs": [{"id": "none", "label": "No device"}, {"id": ""}, {"label": "Others", "items": [{"id": "usb", "label": "USB microphone"}]}]},
  "links": [{"id": "show", "label": "Open the program"}],
  "notes": [{"device": "Speakers", "text": "Microphone"}]
}}
```

Everything but the `id` and `title` of an item is optional.

- `layout`: `columns` puts the items side by side with vertical sliders, in a panel of your own. The
  others are always rows.
- `layout`: `grid` (since Rusty Explorer 0.11.0) has rows too, but the sections are side by side: `"column": true` on a
  section starts the next column. `canvas` is on top of the first one, or over all of them if it is wider than 336. Without
  room for them the sections are one under the other. Toggles are beside the name of their item when they fit.
- `tabs`: with `columns`, `true` shows one section at a time, with their titles as tabs. There is more room for the names of
  devices then.
- `canvas`: a drawing of your own, see below.
- `slider`: `default` is where a double click goes. `curve` `audio` gives the top of a dB scale more room.
- `meter`: its level moves inside of the slider, which is paler with one.
- `apps`: output devices of Windows, by name. The item then lists the apps that play on them, each with its
  volume, which Rusty Explorer handles.
- `menus`: lists for the `menu` of the items, by name, so that several can share one. An option without
  `id` is a line, or a submenu if it has `items`. `"on": true` checks it. The list `context` is the menu of the right button
  in a pinned panel or a widget: its `choose` has an empty `item`.
- `notes`: in the volume panel, a text beside the apps that play on a device.
- `detail`: a second line under the name.
- `picture`: a PNG or JPEG as `data:image/png;base64,...`, instead of the glyph. `round` makes it a circle, for people; with
  `tint`, what is gray in it gets the color of the text.
- `click`: `true` makes the row a button.
- `hero`, beside `sections`: what the panel is about, large at the top. `{"title", "sub", "glyph", "picture", "frame", "id",
  "signs": [{"picture", "glyph", "text", "tip"}]}`. `frame` is a picture around the other one (the edge of a phone); with an
  `id` it can be clicked.
- `message`: `{"title", "text"}`, when there is nothing to show, with `links` to do something about it.

`panel.levels` moves the meters, `{"panel": "mixer", "levels": {"mic": 0.4}}` with 0 to 1 for each item: some
20 times a second is enough, and only while the panel is open.

What the user does arrives as `panel.event`, in order:

| `event` | `value` |
|---|---|
| `slide` | the new value. Many while it is dragged; what you send meanwhile doesn't move it |
| `mute` | `true` or `false` |
| `toggle` | `{"id", "on"}` |
| `choose` | the `id` of the option |
| `click` | none; `item` is the row, or the `id` of the `hero` |
| `link` | none; `item` is the link |
| `wheel` | over the icon on the taskbar: notches, up is positive. `item` is empty |

Send `panel.update` afterwards unless it was a `slide`. `panel.icon` changes the tooltip, or shows a glyph instead of the
icon until it is sent without one.

### Drawings

`canvas` is for what no item can show. It is above the sections; alone in the content, it is all there is in the panel.

```json
{"canvas": {"w": 200, "h": 120, "scale": 1, "ops": [
  {"op": "rect", "x": 10, "y": 10, "w": 180, "h": 60, "radius": 8, "fill": "card", "line": "border", "width": 1},
  {"op": "text", "x": 10, "y": 10, "w": 180, "h": 60, "text": "42%", "size": 28, "weight": 600, "align": "center", "color": "text"}
], "places": [{"id": "reset", "x": 10, "y": 10, "w": 180, "h": 60, "hover": true}]}}
```

The units are pixels at 100% scale, from the left top corner. `scale` makes all of it larger. 800 `ops` at most:

| `op` | |
|---|---|
| `rect` | `x`, `y`, `w`, `h`, `radius`, `fill`, `line` with its `width`. A circle is one with a large `radius` |
| `line`, `poly` | `points`: `[x, y, x, y...]`, `color`. A line has a `width` and round ends |
| `arc` | around `x`, `y` with `radius`, `from` and `to` in turns from the top, clockwise; `width`, `color` |
| `text` | in `x`, `y`, `w`, `h`: `text`, `size`, `weight`, `align`, `color`; `wrap` for several lines |
| `glyph` | `glyph` (a Segoe Fluent Icons code point), `size`, `color` |
| `picture` | `picture`: a PNG or JPEG as `data:`, or `file:` and its full path; `cut`: the part to show, `[left, top, width, height]` in 0 to 1 |

Use the names of the colors, which follow the theme: `text`, `dim`, `accent`, `on_accent`, `border`, `card`, `back`, `danger`.
A percentage makes one transparent (`text/20`). `#RRGGBB` and `#RRGGBBAA` stay the same in both themes.

A click on one of the `places` is a `click` with its `id`; everywhere else the widget is dragged. With `hover` it lights up
under the mouse.

### Widgets

A panel with `"place": "widget"` is on the screen from when you declare it until you leave it out of the capabilities. The
user drags it anywhere, and Rusty Explorer remembers where by the `id` of the panel: use a new `id` for each new one. It
gets `panel.open` like the others. Its buttons and menu (yours is the list `context`) are Rusty Explorer's: when the user closes
it you get `panel.closed`, `{"panel"}`, and have to take it off your list. There is always the `taskbar` panel to add them, so
declare one.

With `"resizable": true` the user can drag its corners. You then get `panel.scale`, `{"panel", "scale"}`, with the `scale`
(0.5 to 3) your `canvas` has to have: keep it, and send `panel.update` with it at once.

To look at a content without running the plugin: `rusty-explorer.exe --panel-shot <folder> <content.json>` draws it to
PNGs, in both layouts and themes.

## Asking Rusty Explorer for things

- **Secrets** (`secret.get`, `secret.set`): refresh tokens, API keys. Kept encrypted for the
  Windows user, per plugin. Rusty Explorer answers these at once, even while it waits for one of
  your answers.
- **settings.set**: change one of your own settings, such as the account the user signed in to.
- **open_url**: a page in the user's browser (sign-in pages), or a place in an app whose scheme is in `schemes`.
- **status**: the line under the plugin in Control Panel > Rustify My Windows > Plugins. Use it for "Signed in as ...",
  "OneDrive is not running", or what went wrong.
- **live.show**: a card that stays on the screen while something is going on, with progress, a clock and buttons:
  [Live notifications](live-notifications.md).
- **notify**: a notification, for things the user should know now. Use it sparingly.

## The exe transport

Rusty Explorer starts the entry exe:

- with the argument `--rusty-plugin` and the environment variable `RUSTY_PLUGIN_API=1`,
- in the plugin folder, with no console window (`CREATE_NO_WINDOW`),
- once per Rusty Explorer process that needs it.

Messages are **one JSON object per line**, UTF-8, on stdin (from Rusty Explorer) and stdout (to
Rusty Explorer). Flush after each line. Don't write anything else to stdout; stderr goes to Rusty
Explorer's log.

When stdin closes, or after `shutdown`, exit. Rusty Explorer ends the process if it doesn't exit
on its own.

Read stdin on one thread and handle requests on others, so that you can read the answer to your
own request (`secret.get`, say) while you handle one of Rusty Explorer's.

A GUI-subsystem exe (no console) is best: started any other way (double-clicked, say), it should
explain that it's a plugin instead of waiting for input. The SDK does that.

A plugin in Python, for instance:

```python
import json, sys

def answer(id, result):
    print(json.dumps({"jsonrpc": "2.0", "id": id, "result": result}), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    if "method" not in msg or "id" not in msg:
        continue  # an answer or a notification
    if msg["method"] == "initialize":
        answer(msg["id"], {"capabilities": {"sidebar": True}})
    elif msg["method"] == "sidebar.items":
        answer(msg["id"], {"items": [{"label": "Projects", "path": "D:\\Projects", "glyph": "E8B7", "expandable": True}]})
    else:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "unknown method"}}), flush=True)
```

(Ship it as an exe, with PyInstaller for example: `entry=` names a file that Windows can start.)

## The DLL transport

A DLL plugin exports three C functions:

```c
typedef void (*rusty_send)(void *ctx, const uint8_t *msg, size_t len);

void *rusty_plugin_open(uint32_t api, rusty_send send, void *ctx);
void  rusty_plugin_message(void *instance, const uint8_t *msg, size_t len);
void  rusty_plugin_close(void *instance);
```

- `rusty_plugin_open`: `api` is the host's API version. Return your instance, or `NULL` to refuse.
  Keep `send` and `ctx`.
- `rusty_plugin_message`: one or more messages (UTF-8 JSON, one per line, not NUL-terminated).
  Rusty Explorer calls it on a thread of its own for the plugin, never on a UI thread, one message
  at a time.
  - Answer Rusty Explorer's requests by calling `send`, on that thread or another.
  - Answers to **your** requests arrive here too, on the thread that called `send`, before `send`
    returns. So a request made from `rusty_plugin_message` gets its answer without a deadlock.
- `rusty_plugin_close`: stop your threads and free the instance. The DLL is unloaded after.

`send` may be called from any thread, until `rusty_plugin_close` returns. Don't let a panic or C++
exception cross these functions; catch everything.

## The Rust SDK

[`plugins/sdk/`](../plugins/sdk) is source you include, with no crates (like the rest of the
repository):

| File | What |
|---|---|
| `rpc.rs` | the `Plugin` trait, `Host` (the plugin-to-host methods, typed), `run_exe` for exe plugins, `export_plugin!` for DLL plugins |
| `oauth.rs` | OAuth 2.0 sign-in in the browser (authorization code + PKCE, loopback redirect), refresh tokens kept as secrets, `call` for JSON APIs |
| `panel.rs` | what is in a [panel](#panels), built with `Content`, `Item`, `Slider` and `Opt`; `Event` for what the user does; `Host::panel_update`, `panel_levels`, `panel_icon` |
| `live.rs` | [live notifications](live-notifications.md): `Live`, `Host::live`, `live_end`, and `LiveEvent` for what the user does |
| `time.rs` | the API's time formats, RFC 3339 parsing |
| `win.rs` | registry, running processes, drives |

It needs `shared/json.rs` (and `shared/http.rs` for `oauth.rs`):

```rust
#![windows_subsystem = "windows"]

#[path = "../../../shared/json.rs"]
mod json;
#[macro_use]
#[path = "../../sdk/rpc.rs"]
mod rpc;

use json::Json;
use rpc::{Host, Plugin};
use std::sync::Arc;

struct Mine;

impl Plugin for Mine {
    fn initialize(&self, host: &Arc<Host>, _params: &Json) -> Result<Json, String> {
        host.status("Ready");
        Ok(Json::obj(vec![("capabilities", Json::obj(vec![("sidebar", true.into())]))]))
    }

    fn request(&self, _host: &Arc<Host>, method: &str, _params: &Json) -> Result<Json, String> {
        match method {
            "sidebar.items" => Ok(Json::obj(vec![("items", Json::Arr(vec![]))])),
            _ => Err(format!("unknown method {method}")),
        }
    }
}

fn main() {
    rpc::run_exe(Mine);
}
```

For a DLL, make the crate a `cdylib`, keep `panic = "unwind"` (the SDK catches panics so they
never cross into Rusty Explorer), and replace `main` with `export_plugin!(Mine);`.

## Crashes and safe mode

Rusty Explorer records each crash of its processes, and which plugin DLLs were loaded.

- A crash **inside** a plugin's DLL turns that plugin off; the user is told at the next start.
- **3 crashes in a row** while DLL plugins were on: **safe mode**. Every DLL plugin stays off
  until the user turns them back on in Control Panel > Rustify My Windows > Plugins.
- After a crash of the shell, a new one starts. After 6 in a row, Windows Explorer starts
  instead, so the user keeps a desktop.

Exe plugins aren't affected: a crashing exe only ends itself. It is started again when it's next
needed, but not more than once a minute.

## Testing a plugin

1. Build it, then point Rusty Explorer at the folder that holds your plugin folder:
   ```powershell
   $env:RE_PLUGINS_DIR = "D:\src\my-plugins"
   rusty-explorer.exe --explorer --standalone
   ```
2. Turn it on in Control Panel > Rustify My Windows > Plugins.
3. Its messages and errors are in Rusty Explorer's log, `%LOCALAPPDATA%\RustyExplorer\logs`.

An exe plugin can be tried without Rusty Explorer, by typing messages into it:

```powershell
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"api":1,"settings":{}}}' | .\my-plugin.exe --rusty-plugin
```

## Publishing

### In your own repository

Anybody can add your GitHub repository to their Store: Control Panel > Rustify My Windows > Store > Add a
repository. It needs nothing but releases:

1. Make a release, and attach your `plugin.ini`, the file in `entry` and the ones in `files`, each on its own (no zip).
   All go to the same folder, so there are no subfolders. Names can have letters, digits, `.`, `-` and `_`.
2. For a new version, raise `version=` in plugin.ini and make another release with all the files. Whoever has the plugin
   sees the update in the Control Panel.

With several plugins, give each a release of its own, or put them in one with the manifests called `<id>.ini`
(`my-plugin.ini`). Then only the newest release that has that file counts. The store reads the 30 newest releases and
leaves out drafts and the ones marked as pre-release.

- Every version gets a new folder and the old one is deleted, so keep nothing in there: `data_dir` is for that.
- An update stops your plugin (`shutdown`) and starts the new version. A DLL stays loaded until Rusty Explorer restarts.
- An installed plugin is only updated from the repository it came from, and the ids of the official ones can't be used.
- Users are told that nobody checks these plugins. Say in your README what yours does and what it sends anywhere.
- Uninstalling asks whether to keep or delete what the plugin has in Rusty Explorer: its settings, secrets and `data_dir`.
  Anything it keeps elsewhere stays, so keep nothing elsewhere.

### Private repositories

A private repository works the same way, with a key (a personal access token) in the second field of Add a repository:

1. On GitHub, open [Settings > Developer settings > Personal access tokens > Fine-grained
   tokens](https://github.com/settings/personal-access-tokens/new).
2. Choose an expiration, **Only select repositories** with only this one, and under the repository permissions
   **Contents: Read-only**. Nothing else is needed.
3. Copy the key and paste it in the Store. When it expires, make another one and choose **Change the key** there.

The key is kept encrypted for your Windows user (DPAPI), is only sent to `api.github.com`, and is deleted with the
repository. Whoever you share the plugins with needs access to the repository and a key of their own: don't give them
yours.

### With Rustify My Windows

The official plugins come with the installer, and each is installed and updated on its own from Control Panel >
Rustify My Windows > Store. Their files are in every GitHub release of Rustify My Windows, next to the apps, and
`packages.json` there says which version each is.

To publish one:

1. Put its source in `plugins/<id>/` with its `plugin.ini`, and open a pull request.
2. Add its id to `plugins` of Rusty Explorer in `installer/src/apps.rs`: the installer and the release take it from there.
3. To ship a new version, raise `version=` in plugin.ini (and in its `Cargo.toml`). It goes out with the next release of
   the installer.

A plugin can also be shared as a zip of its folder, without updates: unzipped into
`%LOCALAPPDATA%\RustyExplorer\plugins\`, it shows up in Control Panel > Rustify My Windows > Plugins, off until turned on.

## OAuth client IDs

Signing in to Google or Microsoft needs a client ID registered with them. The calendar plugins use
a built-in one when Rustify My Windows ships it. Until then, or to use your own, register one and
paste it into the plugin's settings.

Microsoft's is built in from the environment variable `RMW_MICROSOFT_SECRET_ID` when the plugins are
compiled; GitHub Actions has it as a secret of that name, so the releases work without setup. Google's client ID and
secret come the same way from `RMW_GOOGLE_CLIENT_ID` and `RMW_GOOGLE_CLIENT_SECRET`, once those are set. This
keeps the ID out of the repository, not out of the program: anyone can read it in the exe or in the
address of the sign-in page. That is how desktop apps work: it is not a password and gives no access by itself.

### Google (Google Calendar plugin)

1. In the [Google Cloud console](https://console.cloud.google.com/), create a project, then enable
   the **Google Calendar API** (APIs & Services > Library).
2. APIs & Services > OAuth consent screen: set it up (External), and add the scopes
   `.../auth/calendar`, `openid` and `email`. While the app is in testing, add your account under
   *Test users*.
3. APIs & Services > Credentials > Create credentials > OAuth client ID. Choose **Desktop app**.
4. Copy the **client ID** and **client secret** into the plugin's settings. Google doesn't treat a
   desktop client's secret as secret, but the plugin keeps it encrypted anyway.

The sign-in redirects to `http://127.0.0.1:<port>/`, which Desktop app clients allow on any port.

### Microsoft (Microsoft Calendar and OneDrive Sync plugins)

1. In the [Microsoft Entra admin center](https://entra.microsoft.com/), App registrations > New
   registration.
2. Supported account types: **Accounts in any organizational directory and personal Microsoft
   accounts**.
3. Redirect URI: platform **Public client/native (mobile & desktop)**, URI `http://localhost`.
4. API permissions: Microsoft Graph, delegated: `User.Read`, `offline_access`, and
   `Calendars.ReadWrite`, `Contacts.ReadWrite` and `MailboxSettings.Read` (Microsoft Calendar; the second one
   to add birthdays, which Outlook keeps in the contacts, and the third for the colors of Outlook's categories) or `Files.ReadWrite` (OneDrive Sync). One registration with all of them
   serves both plugins.
5. Copy the **Application (client) ID** into the plugin's settings. No secret is needed.

The sign-in redirects to `http://localhost:<port>/`; Microsoft allows any port for `localhost`.
