# Changelog

What changed in each version of Rustify My Windows, for the people who use it. The Control Panel shows this file
(Rustify My Windows > Changelog), and each GitHub release has its section. Add a line under "Next version" with
every change a user can notice; on a release its title becomes the version and date.

## 0.10.0-beta (29 December 2026)

### Rusty Explorer 0.7.0-beta

- Graphics (experimental), a new page in Control Panel > Rustify My Windows: choose for each app whether its windows are drawn with the graphics card. All are off until you turn them on, and an app changes when it is restarted
- Desktop: icons stay where they were in Windows Explorer. Rusty Explorer reads and writes the same layout as Windows, with its icon size, Auto arrange and Align to grid
- Desktop: the layout that older versions of Rusty Explorer kept is deleted, and the one of Windows takes its place
- Desktop: icons can be large, medium or small
- Taskbar and Start: no more colored corners behind the icons of some apps from the Store

### Rusty Task Manager 0.9.0-beta

- Can be drawn with the graphics card (experimental, off by default)

### Rusty Paint, Photos, Camera and Calculator 0.4.0-alpha

- Can be drawn with the graphics card (experimental, off by default)

## 0.9.2-beta (29 December 2026)

### Rusty Explorer 0.6.2-beta

- Voicemeeter is a plugin now. An update brings it on a PC that has Voicemeeter; otherwise tick it in the installer
- Plugins can add to the volume, network, battery and Quick Settings panels, and can have a panel of their own with an icon on the taskbar
- Plugin store (Control Panel > Rustify My Windows): install plugins one by one, without opening the installer
- Plugin store: add GitHub repositories of other people, or your own; their plugins are installed and updated from there, without administrator rights
- The Plugins page says when a plugin has an update, with a button to install it, and the Updates page has them too
- Taskbar: drag the icons beside the clock (network, volume, Quick Settings, battery, language, and the ones of plugins) to put them in another order
- Volume: the slider and the level of the sound are one bar
- Volume: a slider of a plugin has a mark where a double click takes it

### Voicemeeter plugin 0.1.0-alpha

- Choose where it goes (Control Panel > Rustify My Windows > Plugins): a tab in the volume panel, or a wide panel of its own with the faders side by side
- Choose its icon: VM in color, VM without color, or the faders
- With a panel of its own, the mouse wheel over its icon changes the bus you choose
- Buttons to open Voicemeeter, to start it when it is closed, and to restart its audio engine

## 0.9.1-beta (28 December 2026)

### Rusty Explorer 0.6.1-beta

- Volume: double-click the slider of a Voicemeeter input or output to put it back at 0 dB

## 0.9.0-beta (28 December 2026)

### Rustify My Windows

- Every app and plugin is updated on its own: only what changed is downloaded from GitHub
- A notification and an icon near the clock tell when there are updates, with a button to never show it again
- Updates can install themselves (off unless you turn it on); what is open keeps running until it is restarted
- Looking for updates can be turned off, and then nothing runs in the background
- The installer that stays on the PC no longer has a copy of every app inside, so it takes far less space
- Report a bug: opens the form on GitHub with the program and versions filled in (Control Panel > Rustify My Windows, or the installer's window)

### Rusty Explorer 0.6.0-beta

- Control Panel: the section Rustify My Windows has the updates, this changelog, the options of Rusty Explorer and a page with the options of each other app
- Moving files: what was skipped, or was already in the destination, is no longer deleted from where it was
- Folder Options: a page with the options of Windows' dialog, among them single click, check boxes, drive letters, the preview pane and what a search looks at
- Search looks inside files and archives too, with names first
- Recycle Bin of its own, on the same files as Windows' one: many items go to it at the same time
- Copying, moving, deleting and searching: choose how many threads each starts with, and change them while a transfer runs
- Files with names Windows can't handle, such as nul, can be opened, renamed and deleted
- Open with: a window of its own to choose the program for a file, once or always
- Calendar: events that repeat every day, week, month or year, birthdays, and new calendars in Google and Outlook accounts
- Right-click a picture to set it as the desktop background
- Rusty Snipping Tool: the pen is ready when it opens, and every edit goes to the clipboard at once
- Windows' Calculator, Notepad and Snipping Tool open ours in Start, pins and Run, with a switch for each
- The Settings pin in Start opens the settings of our Control Panel
- Voicemeeter: a slider no longer jumps while it is dragged

### Rusty Notepad 0.1.0-alpha

- New app: the classic Notepad, small and fast, with tabs if you want them

### Rusty Task Manager 0.8.0-beta, Calculator, Camera, Photos and Paint 0.3.0-alpha

- Their options are in the Control Panel too, and an open window takes most changes at once

### Plugins 0.3.0

- Google Calendar and Microsoft Calendar: repeating events, birthdays and new calendars

## 0.8.0-beta (27 December 2026)

### Rusty Explorer 0.5.0-beta

- Calendar window: the whole month with its events, and the calendars to show
- Events have a window of their own, with color tags, formatted notes, pictures, attachments, guests and the link to the meeting
- Choose the calendar for new events and which calendars are shown
- App icons: for each app, our icon or the one of the Windows app it replaces
- Open and Save As dialogs: folders can be changed and files saved again in Chrome, Edge and other browsers
- Open and Save As dialogs: a folder whose files are all of other types no longer says it is empty

### Plugins 0.2.0

- OneDrive Sync, Google Calendar and Microsoft Calendar: several accounts at the same time
- Microsoft Calendar and OneDrive Sync: sign in without setting up a client ID
- Microsoft Calendar: repeating events show their title, and holidays are all-day

### Rusty Task Manager 0.7.0-beta

- Shows the icon chosen in App icons

### Rusty Calculator, Camera, Photos and Paint 0.2.0-alpha

- Show the icon chosen in App icons

## 0.7.0-beta (26 December 2026)

### Rustify My Windows

- Reinstall and Uninstall for each app, and safe updates over what is installed
- Everything starts on a clean or stripped-down Windows, such as tiny11
- Repairs Windows' cloud files driver when OneDrive Sync needs it

### Rusty Explorer 0.4.0-beta

- Control Panel: Windows' settings, the classic Control Panel and Rusty Explorer's settings in one window, with one search and three looks (Forged, Classic, Modern)
- Separate panels for the network, volume and battery, which slide out from under the taskbar on the GPU
- The clock opens a watch with the seconds above the calendar; the bell shows only the notifications
- Keyboard layouts: a button in the taskbar with the list, and Win+Space
- Personalization: themes, our own pictures, a background for each display, dark mode on a schedule and a lock screen slideshow
- The desktop comes back by itself after a crash or hang
- Rusty Snipping Tool: draw on, highlight, crop, copy the text of, share and print a screenshot
- Thumbnails of PDFs, faster ones of pictures and videos, kept for the next time
- Transfers: a graph of the speed, the folders and the time left
- Paste files copied in another computer's window, in a mail or in an archive
- Two buttons in the status bar switch between details and thumbnails
- Taskbar: buttons follow the mouse when they are rearranged, and web apps of Chrome and Edge stay pinned
- Drives and Windows' own folders can't be deleted or moved by accident, and drives can be renamed
- Date and time formats: more to choose from, or type your own
- Plugins are a page of the Control Panel, each with its icon

### OneDrive Sync 0.1.0-alpha

- New plugin: keeps a folder in sync with OneDrive without Microsoft's app, with files that are only online until they are opened
- An icon near the clock with the progress and a tree to choose what stays on the PC

### Rusty Task Manager 0.6.0-beta

- Memory of virtual machines: committed and reserved, against all they have
- Restart for the desktop, and running explorer brings Rusty Explorer back

### New apps

- Rusty Calculator: standard, scientific, programmer and unit converter
- Rusty Camera: photos and videos
- Rusty Photos: picture viewer, gallery by date and editor
- Rusty Paint: layers, transparency and full undo

## 0.6.1-beta (8 December 2026)

### Rustify My Windows

- Choose which plugins to install
- Switch to Rusty Explorer right after installing it, without signing out

## 0.6.0-beta (8 December 2026)

### Rusty Explorer 0.3.0-alpha

- Plugins: OneDrive, Google Drive, Google Calendar and Microsoft Calendar
- Events in the calendar under the clock, with reminders

## 0.5.0-beta (7 December 2026)

### Rustify My Windows

- First release: one installer for Rusty Explorer and Rusty Task Manager, with a System Restore point before each change
- Updates from GitHub

### Rusty Explorer 0.2.0-alpha

- Open and Save As dialogs of its own in every app
- Desktop icons can be dragged anywhere, with or without the grid
- Log files with crash and hang reports

## Before the first release (5 to 7 December 2026)

### Rusty Explorer, called BetterShell then

- Taskbar on any edge and every display, with window previews, pins, a notification area to arrange by dragging, and the Start menu
- File manager with tabs, a sidebar to arrange, FTP servers, thumbnails, eight views and fast transfers
- Snapping, Snap Layouts and Snap Assist
- Screenshots and screen recordings with Win+Shift+S
- Control Panel, right-click menu you can edit, quick settings, sound mixer and Voicemeeter

### Rusty Task Manager, called TaskMaster then

- Processes, performance, details, services and Resource Monitor in one window, with the looks of Windows 11, 10 and 7
- GPU and virtualization pages, and a place as the default task manager
