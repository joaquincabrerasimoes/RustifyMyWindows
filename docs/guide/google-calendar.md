# Google Calendar

[Español](es/google-calendar.md) · [Index](README.md)

Shows Google Calendar events when you click the clock and in the Calendar window; you can change events there.

## Where you see it

Click the clock for events in the day panel. The Calendar window has the signed-in Google calendars in its side list.

![The Calendar window with made-up events](../images/calendar.png)

## What you can do

Sign in to Google on the Plugins page. Click the clock and choose a day, or open Calendar to create and edit an event.

## Settings

- **Sign in to Google**: Opens Google in your browser. Rusty Explorer keeps the sign-in encrypted for your Windows account.
- **Sign out**: Disconnects the Google account and clears its events from Rusty Explorer.
- **Account**: Filled in when you sign in.
- **OAuth client ID**: Leave empty to use the built-in one. To use your own, create a "Desktop app" client in Google Cloud (see docs/plugins.md).
- **OAuth client secret**: The secret that comes with your own Desktop app client ID.

## What it needs

A Google account. The release has a built-in OAuth client ID; your own is optional.

## Data and privacy

It requests calendars and events from `www.googleapis.com/calendar/v3` and sends edits there. Google sign-in uses `accounts.google.com` and `oauth2.googleapis.com`. Rusty Explorer caches events locally and encrypts the sign-in for your Windows account.

## If something goes wrong

If events are missing, check the signed-in account and whether its calendar is ticked in the Calendar window.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Google Calendar](../../plugins/google-calendar/src/main.rs)
