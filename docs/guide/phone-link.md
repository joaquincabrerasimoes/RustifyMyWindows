# Phone Link

[Español](es/phone-link.md) · [Index](README.md)

Adds a phone icon to the taskbar; click it for battery, messages, calls and recent activity from Phone Link.

## Where you see it

The phone control beside the clock is marked 1; its recent activity panel is marked 2.

![Phone icon beside the clock and recent activity panel](images/phone-link.jpg)

## What you can do

Click the phone icon. Select Messages, Calls or Send files to open that part of Phone Link; click a recent item to open it there.

## Settings

- **Icon**: On the taskbar.
- **Show what is recent**: The last messages, calls and notifications of the phone. Turn it off if other people see your screen.

## What it needs

Phone Link installed and connected to a phone.

## What it does not do

It opens Phone Link for messages and calls; it does not pair the phone itself.

## Data and privacy

It reads the local data written by Phone Link for Start. Phone Link talks to the phone. This plugin reads its local data, including recent messages, and does not send them itself.

## If something goes wrong

If the panel is empty, open Phone Link and reconnect the phone. Turn on Show what is recent only if you want recent items visible on screen.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Phone Link](../../plugins/phone-link/src/main.rs)
