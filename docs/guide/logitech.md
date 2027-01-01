# Logitech

[Español](es/logitech.md) · [Index](README.md)

Adds a taskbar panel for supported Logitech mice and cameras, with device controls and battery details.

## Where you see it

The mouse or camera control is marked 1; its controls are marked 2.

![Logitech icon beside the clock and mouse controls](images/logitech.jpg)

## What you can do

Click its taskbar icon. On a supported mouse, use the speed slider or choose a lighting effect; a supported camera has its own controls.

## Settings

- **Fastest pointer speed of the slider**: The slider ends there, so that it is easy to choose the speeds that are used.
- **Icon**: On the taskbar.

## What it needs

A Logitech mouse that speaks HID++ 2 for the available controls, or a BRIO, 500, 501, 505, 4K Stream Edition or MX Brio camera for the field-of-view control.

## Data and privacy

It reads the supported connected device. Controls you use send changes to that device. Plugin settings are kept on this PC.

## If something goes wrong

If the icon is absent, reconnect the supported device and check whether another program has exclusive control of it.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Logitech](../../plugins/logitech/src/main.rs)
