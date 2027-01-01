# Battery Monitor

[Español](es/battery-monitor.md) · [Index](README.md)

Shows wireless device battery levels on the taskbar; click a gauge for details and settings.

## Where you see it

The battery control beside the clock is marked 1; the device readings are marked 2.

![Battery gauge beside the clock and device settings window](images/battery-monitor.jpg)

## What you can do

Click a battery gauge to see the devices and their levels. Open Configure Battery Monitor on the Plugins page to choose what the gauges show.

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
