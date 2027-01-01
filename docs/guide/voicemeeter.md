# Voicemeeter

[Español](es/voicemeeter.md) · [Index](README.md)

Adds a Voicemeeter tab to the volume panel: click the volume icon to move strips, buses and routing.

## Where you see it

Click the volume icon marked 1. The Inputs tab of the Voicemeeter mixer is marked 2; its strips and bus buttons fill the panel.

![Volume icon and Inputs tab of the Voicemeeter mixer, with strips and buses](images/voicemeeter.jpg)

## What you can do

Choose the Voicemeeter tab. Drag a strip fader to change its gain; use A1–A5 or B1–B3 on that strip to change where it plays.

## Settings

- **Show it**: A panel of its own is wide, with the faders side by side, and has its icon beside the volume one.
- **Icon**: On the taskbar with a panel of its own, or on its tab in the volume panel.
- **Top of the faders**: Choose from +12 dB, +6 dB, 0 dB.
- **Mouse wheel over its icon changes**: Only with a panel of its own. A bus this edition of Voicemeeter doesn't have means A1.

## What it needs

Voicemeeter running on this PC.

## What it does not do

It sends control changes to Voicemeeter; it does not route audio without Voicemeeter running.

## Data and privacy

It reads the running Voicemeeter program. Controls you use send changes to Voicemeeter; the plugin settings are kept on this PC.

## If something goes wrong

If the tab is absent, start Voicemeeter and check Show it on the Plugins page.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Voicemeeter](../../plugins/voicemeeter/src/main.rs)
