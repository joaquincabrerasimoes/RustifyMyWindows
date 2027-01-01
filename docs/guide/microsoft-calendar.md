# Microsoft Calendar

[Español](es/microsoft-calendar.md) · [Index](README.md)

Shows Outlook or Microsoft 365 events when you click the clock and in the Calendar window; you can change events there.

## Where you see it

Click the clock for events in the day panel. The Calendar window has the signed-in Outlook or Microsoft 365 calendars in its side list.

![The Calendar window with made-up events](../images/calendar.png)

## What you can do

Sign in to Microsoft on the Plugins page. Click the clock and choose a day, or open Calendar to create and edit an event.

## Settings

- **Sign in to Microsoft**: Opens Microsoft in your browser. Rusty Explorer keeps the sign-in encrypted for your Windows account.
- **Sign out**: Disconnects the Microsoft account and clears its events from Rusty Explorer.
- **Account**: Filled in when you sign in.
- **Application (client) ID**: Leave empty to use the built-in one. To use your own, register an app in Microsoft Entra with the redirect URI http://localhost (see docs/plugins.md).

## What it needs

An Outlook.com or Microsoft 365 account. The release has a built-in application ID; your own is optional.

## Data and privacy

It requests calendars and events from `graph.microsoft.com/v1.0` and sends edits there. Sign-in uses `login.microsoftonline.com`. Rusty Explorer caches events locally and encrypts the sign-in for your Windows account.

## If something goes wrong

If events are missing, check the signed-in account and whether its calendar is ticked in the Calendar window.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Microsoft Calendar](../../plugins/microsoft-calendar/src/main.rs)
