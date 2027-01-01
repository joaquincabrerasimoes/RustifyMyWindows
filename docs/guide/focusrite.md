# Focusrite

[Español](es/focusrite.md) · [Index](README.md)

Adds a taskbar panel for supported Scarlett 4th Gen interfaces, with input gain, levels, 48V and Air controls.

## Where you see it

The Scarlett control is marked 1; input gain and switches are marked 2.

![Focusrite icon beside the clock and Scarlett input controls](images/focusrite.jpg)

## What you can do

Connect the interface, click its icon and move an input Gain slider. Use 48V, Instrument, Air or Clip Safe only for the input you intend to change.

## Settings

- **Icon**: On the taskbar.

## What it needs

A Scarlett Solo, 2i2 or 4i4 of the 4th generation, with Focusrite’s Windows driver.

## Data and privacy

It reads the supported connected device. Controls you use send changes to that device. Plugin settings are kept on this PC.

## If something goes wrong

If the panel cannot find it, check the Focusrite driver and the USB connection. Only 4th generation Solo, 2i2 and 4i4 are supported.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Focusrite](../../plugins/focusrite/src/main.rs)
