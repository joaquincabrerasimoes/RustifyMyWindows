# Rusty Task Manager

[Español](es/rusty-taskmanager.md) · [Index](README.md)

Opens with Ctrl+Shift+Esc to show processes, performance, startup apps, services and Resource Monitor.

## Where you see it

Press Ctrl+Shift+Esc to open its Processes page; Performance and Resource Monitor are in its navigation.

![The Performance page of Rusty Task Manager](../images/task-manager.png)

## What you can do

Select Processes to sort or end a task, or Performance to inspect the CPU, memory and disks. Check the task name before ending it.

## Settings

- **Theme**: Colors of the whole window
- **Navigation**: A sidebar as in Windows 11, or the classic tabs
- **Title bar**: With the search box, or the standard one of Windows
- **Graphs**: Filled, the green grid of Windows 7, or plain lines
- **Row density**: Height of the rows of lists
- **Heat map colors**: Shade the columns by how much is used
- **Smooth graphs**: Soft edges and round corners
- **Menu bar**: File, Options, View and Help
- **Status bar**: Processes, CPU and memory at the bottom
- **Start page**: Chooses the page shown when Task Manager opens.
- **Update speed**: How often the numbers change
- **Group processes**: By type as in Task Manager, by the program that started them, or not at all
- **Always on top**: Keeps its window above other windows.
- **Minimize on use**: After switching to an app or ending it
- **A CPU graph for each logical processor**: Splits the CPU history into one graph per logical processor.
- **Show kernel times**: A second, darker line in the CPU graphs
- **Network and disk use of each process**: With a kernel trace, while it runs as administrator
- **GPU use**: Of each engine and each process

## Data and privacy

It reads process, performance, hardware, service and startup information from Windows. It keeps its settings in %APPDATA%\RustyTaskManager\settings.ini.

## If something goes wrong

If a reading is unavailable, try its other performance page or run with the permissions that the reading requires.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Apps and choose Uninstall. You are asked whether to keep its settings and data, or delete them. Without Rusty Explorer, open the Rustify My Windows installer, untick this app and apply the change; that keeps its settings.

Source: [Rusty Task Manager](../../apps/Rusty%20Task%20Manager/README.md)
