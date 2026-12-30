# Battery Monitor

The batteries of wireless mice, keyboards, headsets, controllers, earbuds and phones as icons and panels on Rusty Explorer's taskbar.

- As many icons as you want, up to 32: one for all the devices, or one for each, with its symbol, six styles and any color, on all displays or only on the ones you choose.
- A click opens a panel with the details, which can be pinned to the screen.
- Its window (**Settings** in a panel, or **Configure Battery Monitor** in Control Panel > Rustify My Windows > Plugins) has the icons, every device (name, type, warning, hidden) and how often they are read.
- Warnings when a battery is low, at 10% and 5%, and if you want when it is full.

It only ever asks a device for its battery: it never changes anything in one. It sends nothing over the network.

[PORTING.md](PORTING.md) has every driver and its state, [CREDITS.md](CREDITS.md) where the protocols come from, [DESIGN.md](DESIGN.md) how it is made. `battery-monitor.exe --shot <folder>` draws its window with made-up devices to .bmp files, and writes the panels for `rusty-explorer.exe --panel-shot`.
