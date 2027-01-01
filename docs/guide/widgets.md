# Widgets

[Español](es/widgets.md) · [Index](README.md)

Adds a Widgets icon to the taskbar; use it to place clocks, meters, weather and picture puzzles on the desktop.

## Where you see it

The Widgets control is marked 1; a desktop widget is marked 2.

![Widgets icon beside the clock and desktop widgets](images/widgets.jpg)

## What you can do

Click Widgets and add a clock, meter, weather card or picture puzzle. Drag the widget on the desktop and resize it by its corners.

Choose **Clock** for hands or digits, **CPU Meter** for processor and memory, **GPU Meter** for graphics activity, **Weather** for the place you entered in Plugins, or **Picture Puzzle** to slide image tiles.

![Clock widget](images/widgets-clock.jpg) ![CPU Meter widget](images/widgets-cpu.jpg)

![GPU Meter widget](images/widgets-gpu.jpg) ![Weather widget](images/widgets-weather.jpg) ![Picture Puzzle widget](images/widgets-puzzle.jpg)

## Settings

- **Weather: place**: A city, with its country if there are several: London, Canada. Several places go with a semicolon between them, and each weather widget can show one. The weather comes from Open-Meteo.com, which is asked about these places. Without a place nothing is asked.
- **Weather: units**: Choose from Like Windows, Celsius, km/h, Fahrenheit, mph.
- **Weather inside the taskbar**: The sky and how warm it is in the first place, or the one chosen in it. Click it for the next days. Drag it where you like, also to the other side of the Start button.
- **Icon**: On the taskbar.
- **Show the icon on the taskbar**: Without it, add, change and remove widgets here, with the button “Add or change widgets”, or with a right-click on one of them.
- **Add or change widgets**: Opens the widget list so you can add a kind or change an existing widget.

## What it needs

A network connection for weather; the other widgets work locally.

## Data and privacy

It reads the local clock and computer measurements. Weather asks Open-Meteo about the places entered in Settings; without a place it makes no weather request.

## If something goes wrong

If weather stays blank, enter a place on the Plugins page and check the network connection.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Widgets](../../plugins/widgets/src/main.rs)
