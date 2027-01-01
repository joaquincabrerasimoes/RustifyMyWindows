# Voicemeeter

[Español](es/voicemeeter.md) · [Index](README.md)

Moves the strips, buses and routing of Voicemeeter from the volume panel, or from a panel with its own taskbar icon.

## Where you see it

The setting **Show it** chooses one of two places.

### In the volume panel

This is how it starts. Click the volume icon, marked 1, and choose the Voicemeeter tab, marked 2. Inputs and buses are one under the other.

![Volume panel opened from the volume icon, with the Voicemeeter tab chosen](images/voicemeeter.jpg)

### In a panel of its own

Voicemeeter then has its own icon on the taskbar, marked 1, and the volume panel has no Voicemeeter tab. Click the icon to open the wide panel, marked 2, with the faders side by side.

![Wide Voicemeeter panel with its inputs, opened from its own taskbar icon](images/voicemeeter-panel.jpg)

Its Buses tab has the outputs.

![The same panel with the Buses tab chosen](images/voicemeeter-buses.jpg)

## What you can do

Drag a strip fader to change its gain; use A1–A5 or B1–B3 on that strip to change where it plays.

## Settings

The settings button at the top of its own panel, or **Voicemeeter settings** at the bottom of its tab in the volume panel, opens them.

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
