# Battery Monitor

[Español](es/battery-monitor.md) · [Index](README.md)

Shows wireless device battery levels on the taskbar; click a gauge for details and settings.

## Where you see it

Each device has its own icon on the taskbar, marked 1. Click one to open its panel, marked 2.

![Battery icons of a headset, a controller and a mouse on the taskbar, and the panel of the headset](images/battery-monitor.jpg)

The same icons from near: a headset with its spare battery in one icon, a controller and a mouse. Green is half or more, amber is less, and red is when it warns you. Below are the other styles: bar, battery, outline, ring and text.

![The battery icons enlarged, and the other icon styles](images/battery-monitor-icons.jpg)

Settings in the panel opens the window where you choose the icons and the devices.

![Window of Battery Monitor with its devices](images/battery-monitor-settings.jpg)

## What you can do

Click a battery icon to see the details of that device. Open Configure Battery Monitor on the Plugins page to add an icon for a device and choose its style, its color, and a second battery for the same icon.

## Settings

- **Configure Battery Monitor**: Opens the window for icon styles, devices and reading intervals.
- **Detailed log**: After each reading the log says, for every device of this PC, which driver took it or why none did. For reports of devices that aren't found: turn it on, wait a minute, and send the files of the log folder. It has no names, serial numbers or addresses.
- **Open the log folder**: Opens the folder containing the battery reading log.

## What it needs

A supported wireless device.

## Data and privacy

It reads supported wireless devices for battery readings. The plugin does not change devices or send data over the network. Its detailed log omits names and device addresses.

## If something goes wrong

If a device is absent, open Configure Battery Monitor and check whether its driver is supported; Detailed log can explain a failed reading.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Battery Monitor](../../plugins/battery-monitor/src/main.rs)
