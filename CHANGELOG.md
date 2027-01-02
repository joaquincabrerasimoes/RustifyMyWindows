# Changelog

What changed in each version of Rustify My Windows, for the people who use it. The Control Panel shows this file
(Rustify My Windows > Changelog), and each GitHub release has its section. Add a line under "Next version" with
every change a user can notice; on a release its title becomes the version and date.

## Next version

### Installer

- There is an online installer: a small program to download once, which gets the newest version each time it runs and downloads only what you tick

## 0.15.1-beta (2 January 2027)

### Rusty Explorer

- Programs that ask Windows where the taskbar is get the right answer, so those that open their window beside it can find it
- The taskbar does less work while nothing happens: it only watches the pointer when it hides itself, and no longer copies all settings each time it is drawn
- The programs that start with Windows are no longer started a second time when Windows has to start the desktop again (for example after ending it in Task Manager)
- Start no longer opens by itself after a shortcut with the Win key, pressed while a program run as administrator is in front
- A minimized window of a program run as administrator comes back when you click it on the taskbar
- It can use Rusty Shell, when it is installed, in the place of Microsoft's program behind it; General has a switch. If it fails, Microsoft's comes back by itself
- The snap layouts at the top of the screen look and move more like Windows': the bar looks out while you drag and slides down when you come near, the window shrinks to a small picture at the pointer, the area it will take grows from one place to the next, and the window flies there when you let go
- Win and the arrow keys move a window smoothly. Win+Down first lets go of a maximized or snapped window, back to where it was, and only minimizes it when you press it again; Win+Up on half of the screen makes it a quarter, and Win+Left or Right at the side goes on to the next screen
- Win+Z shows the layouts in the new look
- The snap layouts and the choice of a window for the rest of the screen look like the panels of the taskbar, with their colors, dark or light
- The light in the snap layouts glides from zone to zone, and the area on the screen stays while you go from one layout to the next. All of it also moves in a remote session or the window of a virtual machine, where nothing did
- Rusty Snipping Tool plays videos: play and pause (Space), go to any point, back and forward (arrow keys), and the sound on or off (M)
- Recording a window follows it when you move it, and the recording ends when the window is closed. If its size changes, it is fitted into the video; while it is minimized, the last picture stays
- Control Panel > Rustify My Windows > Screen capture: a new snip can always start as a picture, always as a video, or as what you used last
- Start opens and closes with each press of the Win key, however fast, also while a program run as administrator is in front
- When a program can't start as administrator from Start, a notification says why
- Start slides out from the taskbar like the other panels, and takes what you type while it does
- Control Panel > Rustify My Windows: Animations can follow Windows, or be on or off always
- Snapped windows no longer leave a thin gap at the edges of the screen and above the taskbar
- The volume and brightness keys show their level above the taskbar
- Emoji are in color in Start, the file manager, notifications, and the boxes where you type
- With several screens, a video in full screen on one is no longer partly covered by the taskbar when you click a window on another
- The File Explorer that Windows pins to the taskbar of a new account opens our file manager, not Windows' own
- The Status column of OneDrive and Google Drive is wide enough for its texts
- The panel of a plugin has a button for its settings, for example to choose whether Voicemeeter is in the volume panel or in one of its own. Its tab in the volume panel has one too
- The keys for play, pause, next and previous work whichever window is in front, and so do those that open the mail, the browser or the music player
- Undo and redo in folders and on the desktop (Ctrl+Z, Ctrl+Y, and in the menus): for copying, moving, renaming, creating and the Recycle Bin. It never replaces a file, and leaves alone a copy that was changed since
- Safely Remove Hardware: an icon beside the clock while an external drive is connected, and Eject in the menu of the drive. If something still uses it, it says so
- Disk images (ISO, IMG, VHD, VHDX) open as a drive with a double click, and Eject takes them out again
- Show in folder in browsers and other apps opens our file manager with the file selected; there is a switch for it
- Alt+Tab and Win+Tab show live pictures of the windows, without Rusty Shell too. Multitasking has a switch
- Win+V shows the clipboard history in a window of ours, with a search, pictures and paste as plain text. The page Tools has a switch
- Win+. opens a panel of emoji like the ones of the taskbar: categories, a search in your language and in English, skin tones, kaomoji and special characters. The window you write in keeps the focus, so you can add several
- Win+H types what you say. Control Panel > Rustify My Windows > Tools has its language: the one of the keyboard, or always the same one, so it also works while the keyboard is in a language without dictation. It uses Windows' speech recognition, and the older one of the PC if that can't start. When the language isn't installed yet, Settings opens our page that installs it
- Screen readers can read the taskbar and Start, and press what is in them
- The Office key and its shortcuts work: Ctrl+Alt+Shift+Win alone opens Microsoft 365, and with W, X, P, O, T, D, N, L or Y Word, Excel, PowerPoint, Outlook, Teams, OneDrive, OneNote, LinkedIn and Viva Engage. Control Panel > Rustify My Windows > Office shortcuts chooses what each opens: another app (for example of LibreOffice), a program file, a web page or nothing
- More shortcuts: Win+P (project), Win+K (cast), Win+U (accessibility), Win+Pause (about this PC), Win+B and Win+T (to the icons and buttons of the taskbar with the keyboard), Win+comma (look at the desktop), Win+Home (minimize the others), Win+Shift+M (bring back), Win+Shift+arrows, and Win with Shift, Ctrl or Alt and a number
- "Always" in Open with is protected: Windows asks for administrator rights, so no program can change it unseen. Programs you chose before are offered first the next time you open such a file, to confirm them
- Default apps in the Control Panel shows and changes those choices with our own window. If you choose Rusty Explorer for a file type in Windows Settings, other programs should open it with your choice too. This is new and little tested

### Store
- It has a new look: tabs for the apps, the plugins and those from other repositories, a picture on each, and a bar at the bottom with what you can do with the marked ones
- Each app and plugin has a button to its guide on GitHub
- Apps and plugins can be uninstalled here, one or several at once. It asks whether to keep their settings and data for the next time, or delete them
- Your private repositories on GitHub can be added too, with a key you make there. The key is kept encrypted and only sent to GitHub

### Plugins
- Every plugin and app has a guide on GitHub, in English and Spanish: where it shows up, what it does, its settings, what it needs and what it reads. "Learn more about" opens it, on the pages Plugins and Updates, on the page of each app and in the installer
- Most plugins and apps show a picture of what they add, and their descriptions say where to find it
- A plugin of another repository can have a guide too (`guide=` in its `plugin.ini`)

### Battery Monitor 0.2.4-alpha

- Its window has the colors of its panel: your accent color, and dark menus in dark mode

### Rusty Calculator 0.4.3-alpha, Rusty Camera 0.5.2-alpha, Rusty Photos 0.4.3-alpha and Rusty Paint 0.4.2-alpha

- Their menus are dark in dark mode
- Rusty Camera opens the camera privacy settings in our Control Panel when Rusty Explorer is installed, not in Windows Settings

### Rusty Shell 0.1.0-alpha (new, experimental)

- An optional part for Rusty Explorer, on Windows 11 25H2 and 26H2: our own program for what Microsoft's ShellAppRuntime.exe did behind it. It opens Settings and other Windows apps, and brings its own Alt+Tab, Win+Tab, desktops (Ctrl+Win+D, Ctrl+Win+arrows) and clipboard history (Win+V)
- Resting the pointer on the maximize button of a window shows the snap layouts
- If it crashes it starts again by itself, but a Windows app that was open then has to be closed and opened again to fill its window

### Installer

- Rusty Shell is in the list, labelled as experimental; it is only installed if you tick it

## 0.15.0-beta (1 January 2027)

### Rusty Explorer 0.11.6-beta

- Dragging files out of an archive that is open in 7-Zip, WinRAR and the like, onto the desktop or a folder: they arrive, instead of "The system cannot find the path specified"

### Focusrite plugin 0.1.0-alpha (new)

- For a Scarlett Solo, 2i2 or 4i4 of the 4th generation, with Focusrite's driver: gain with its level, 48V, instrument, Air, Clip Safe, finding the gain by itself and linking the inputs, without Focusrite Control. The Solo has fewer of them, as its gain is only a knob. The samples a second and, on the 4i4, the volumes are shown too

### Logitech plugin 0.3.0-alpha

- The mouse is shown as it is, with its battery, whether it is charging and, for the G903, how much power it uses (calculated)
- Cameras: brightness, color, focus, zoom, exposure, flicker and whether pictures a second or exposure matters more; field of view and HDR on the BRIO. The size and the pictures a second are chosen for Rusty Camera, as a camera doesn't keep them

### AULA plugin 0.3.0-alpha

- What each key does can be changed: another key, a shortcut, sound and programs, or nothing. A copy of how it was is kept, to go back
- The F99 is no longer taken for an F108; if it is still wrong, the keyboard can be chosen by hand

### SteelSeries plugin 0.2.1-alpha

- The headset is shown as it is, with the state of both batteries

### Rusty Camera 0.5.1-alpha

- Pictures a second can be chosen from the Logitech plugin, and changes made there are taken while it is open

## 0.14.5-beta (31 December 2026)

### Rusty Explorer 0.11.5-beta

- Restarting Rusty Explorer, as after an update, no longer loses your windows: folders with all their tabs, the Control Panel at its page and the Calendar open again where they were
- "Open with" in the right-click menu shows up to five programs: the one that opens this type now, then the ones you opened it with last, and others that make sense for it. No more video players for a ZIP file
- Start: the power menu is larger, and looks like our other menus
- Desktop: the menu of the Recycle Bin and This PC is ours too, with icons, and opens to the left of the mouse when there is no room on its right

## 0.14.4-beta (31 December 2026)

### Rusty Explorer 0.11.4-beta

- Previews of the taskbar: moving the mouse from a button to its previews no longer shows those of the button beside it on the way, and they stay open while the mouse is between the button and them
- Notifications: one that arrives while the notifications are open, or pinned and in view, goes straight into the list, lit up for a few seconds and with its sound, without a pop-up. Calls, alarms and reminders still have theirs
- Start: the power menu has icons and the order of Windows' own: Lock, Sign out, Sleep, Hibernate (only while it is turned on), Shut down and Restart
- Start: shows your full name and your account picture, as Windows does
- Notifications of apps no longer play their sound twice: Windows played it too

## 0.14.3-beta (31 December 2026)

### Rusty Explorer 0.11.3-beta

- Opening a file: Windows' own window to choose a program no longer comes up, ours does. A file without a default app asks, and one with a default app opens with it
- When a new app was installed for a type of file that has a default app, our window says so once: the current default on top, then the new app, the other suggestions and all apps. Turn it off with "Ask when there is a new app for a file" in Control Panel > Rustify My Windows > General

## 0.14.2-beta (31 December 2026)

### Rusty Explorer 0.11.2-beta

- ZIP files open in the file manager, like a folder, and no longer in Windows Explorer. Files in them can be opened, copied and dragged out. Not when you chose another program for them
- Other archives (.7z, .rar, .tar and the like) ask which program to open them with, instead of opening in Windows Explorer. "Always" keeps the choice for that type
- Live wallpapers (Wallpaper Engine and others) that start with Windows: they are told again once the desktop is ready, so they shouldn't need a restart of Rusty Explorer to show

## 0.14.1-beta (30 December 2026)

### Rusty Explorer 0.11.1-beta

- Dragging a window: Windows 11's own snapping no longer works at the same time as ours, with a second bar of layouts at the top of the screen and windows that ended up in another place
- Dragging a window over the bar of layouts: the window and the bar no longer flicker over each other, the window stays in front
- Recording the screen: the taskbar no longer covers the controls that stop the recording
- The menu of the taskbar opens right where you click, also over the taskbar
- Control Panel > Multitasking: "Snap windows" can be turned on again; after turning it off, Windows' own snapping stayed off

### OneDrive plugin 0.3.3 and Google Drive plugin 0.3.3

- The sidebar of the file manager shows the icon of OneDrive or Google Drive, not the one of a folder

### Logitech plugin 0.2.1-alpha

- Lights: a change shows on the mouse at once, and what is saved is used right away, without choosing another profile and coming back. Not tried on a mouse before this release: report it if yours still doesn't
- "All colors" keeps its speed and brightness
- "One color" no longer has a slider of brightness, which did nothing on the mouse

## 0.14.0-beta (30 December 2026)

### Rusty Explorer 0.11.0-beta

- New: Command Palette (Win+Alt+Space). Type to open apps, windows, files and settings, to calculate, search the web or run a command
- New: Color Picker (Win+Shift+C). Click anywhere on the screen to copy its color, in 16 formats
- New: Always on top (Win+Ctrl+T) keeps a window over the others, with a border around it
- New: the shortcuts and options of these three are in Control Panel > Rustify My Windows > Tools
- Start menu, Control Panel, calendar and notifications can be used with the keyboard alone: Tab, the arrows and Enter
- Control Panel: Ctrl+S goes to the search box
- Win+Ctrl+C shows the calendar
- Screenshots: a button takes all displays in one picture
- Screenshots can open in Rusty Snipping Tool right after they are taken, in a new window or in the one that is open: Control Panel > Rustify My Windows > Screen capture
- The Plugin store is now the Store: it has our apps too, and installs everything you select at once, with one administrator prompt and one restart
- In Spanish and other languages the switches of the Control Panel show the whole word: "Desactivado" was cut to "ivado"
- Better translations: the look "Forged" of the Control Panel in five languages, and names of keys and several words in Spanish
- Taskbar: on the other displays, an icon or the weather can be dragged between any of the icons, also the ones that are before the hidden icons on the main display
- Taskbar: the previews of minimized windows show their last picture, not only an icon. The same when Snap Assist offers them
- Desktop: Ctrl and the mouse wheel change the size of the icons, from small to very large
- Notifications of apps are no longer shown twice: Windows' own pop-up was over ours
- Taskbar: the number of new notifications fits in its circle, also "9+"
- Start menu: with the taskbar centered, it opens in the middle of the screen instead of over the Start button
- Calendar: the menu of an event has the links in its notes and place, and joins its meeting. With calendars of Google and Microsoft it needs their new versions too

### Rusty Task Manager 0.9.2-beta, Rusty Calculator 0.4.2-alpha and Rusty Photos 0.4.2-alpha

- Rusty Task Manager: the switches of its settings show the whole word in every language
- Rusty Calculator: "Time" and "Power" of the converter have their right names in Spanish, Portuguese, French, German and Italian, and "Power" in Chinese
- Rusty Photos: the Delete key has its Spanish name

### Google Calendar 0.3.4 and Microsoft Calendar 0.3.3

- They tell Rusty Explorer the links and the meeting of each event

### Logitech, AULA and SteelSeries plugins 0.2.0-alpha

- Their panels are wide instead of long: the settings are side by side, and short ones are on the line of their name
- AULA: the keyboard is drawn twice as large

## 0.13.1-beta (30 December 2026)

### Widgets plugin 0.3.1-alpha

- When the weather can't be read, the widget says why. The log of Rusty Explorer has every request of the weather and how it went, without the name of the place
- The weather is read without the proxy that is set in Windows when it can't be with it
- The place of the weather can be written in more ways, such as "Austin, TX", "London, UK" or "Paris, France" in any language
- The weather inside the taskbar says what is missing while it is only an icon

## 0.13.0-beta (30 December 2026)

### Rusty Explorer 0.10.0-beta

- The icons beside the clock, the Spotify player and the batteries can be dragged to the start of the taskbar, on the other side of the Start button
- The notifications can be pinned to the screen: drag them where you want, and make them larger or smaller by their corners
- The icon of a plugin can have two batteries

### Logitech plugin 0.1.0-alpha

- New: a panel for Logitech mice, which can be pinned: battery, pointer speeds, reports per second, lights, buttons and profiles, read from the mouse and changed on it, without G HUB
- Early version: it hasn't been tried with real devices yet

### AULA plugin 0.1.0-alpha

- New: a panel for the AULA F75, F87 Pro, F99, F99 Pro and F108 with their cable, which can be pinned: effects, brightness, speed, and the color of each key by clicking it
- Early version: it hasn't been tried with real devices yet

### SteelSeries plugin 0.1.0-alpha

- New: a panel for the Arctis Nova Pro Wireless, which can be pinned: both batteries, equalizer, microphone, line out and base station, without SteelSeries GG
- Early version: it hasn't been tried with real devices yet

### Widgets plugin 0.3.0-alpha

- The weather can be inside the taskbar: "Weather inside the taskbar" in its settings or its panel
- Fixed: "Show the icon on the taskbar" did nothing

### Spotify plugin 0.1.1-alpha

- Fixed: "Player on the screen" did nothing

### Phone Link plugin 0.1.1-alpha

- Fixed: turning off what is recent did nothing

### Google Drive plugin 0.3.2 and OneDrive plugin 0.3.2

- Fixed: turning off the Status column did nothing

### Battery Monitor plugin 0.2.3-alpha

- An icon can show the batteries of two devices, one over the other, such as a SteelSeries Arctis Nova Pro Wireless and the spare battery in its base station: "Second battery" in the settings of the icon
- Fixed: "Detailed log" did nothing

## 0.12.2-beta (30 December 2026)

### Rusty Explorer 0.9.2-beta

- Fixed: the volume keys of keyboards, and the volume wheel of headsets that work like them, didn't change the volume of Windows
- The volume panel follows at once what changes the volume outside of it

## 0.12.1-beta (30 December 2026)

### Rusty Explorer 0.9.1-beta

- Fixed: Wallpaper Engine didn't find the place behind the desktop icons, so its wallpapers never appeared

### Battery Monitor plugin 0.2.2-alpha

- Fixed: most devices with a USB receiver were never found, among them Logitech mice such as the G305 and G903, and HyperX headsets
- Fixed: earbuds and headphones that are asked over a Bluetooth connection of their own (Galaxy Buds, Nothing Ear, Sony, Soundcore, Moto Buds, Huawei FreeBuds, Marshall) couldn't be reached
- Fixed: the battery of GameSir controllers over Bluetooth, and of the JBL Flip 7 and Charge 6
- Xbox controllers that were used with Bluetooth before are no longer left out while they are connected in another way
- Fixed: reading an Xbox controller failed when Windows doesn't know the capacity its battery had when new. It has its percentage now, instead of only full, medium or low
- Devices that only say a rough level (full, medium, low...), such as some controllers: choose words or an approximate number, "~60%", in the settings under General. A notice on the device says that it isn't exact
- Xbox controllers with a cable are shown too, as "Wired" when Windows doesn't say their level

## 0.12.0-beta (30 December 2026)

### Rusty Explorer 0.9.0-beta

- Live wallpapers: Rusty Explorer has the place behind the desktop icons where programs such as Wallpaper Engine and Lively Wallpaper draw (experimental)
- The right-click menu of the taskbar can be customized, like the one of files: "Customize this menu..." in it, or Control Panel > Rustify My Windows > Taskbar > Taskbar menu. Order, submenus, your own commands, and more to add: Control Panel, Terminal, Lock, Sleep, Shut down...
- The commands of the right-click menu of files are in your language
- Plugins can draw inside the taskbar, not only have an icon there

### Spotify plugin 0.1.0-alpha

- New: a small player for the Spotify app that is installed, inside the taskbar and on the screen: cover, title, artist, progress, previous, pause and next. Without signing in. Turn it on in Control Panel > Rustify My Windows > Plugins

### Battery Monitor plugin 0.2.1-alpha

- A device, or a part of Windows, that crashes while it is read no longer keeps all the others from being shown
- The devices appear one by one as they are found, without waiting for the last one
- SteelSeries Arctis Nova Pro Wireless: the battery that charges in the base station is shown too, as a device of its own that can have its own icon, also while the headset is off
- Logitech G903: it is asked again while it wakes up, a false level it can give then is no longer shown as 100%, and it says when it is fully charged
- HyperX Cloud Stinger Core Wireless: it is no longer shown as off when its receiver repeats an old answer
- HyperX Cloud II, Cloud III and Cloud Flight S say when they are fully charged, and more receivers of the Cloud II and Cloud Alpha Wireless are known
- A log of its own, with what was found, by what, and what failed: "Open the log folder" in the settings of the plugin. It has no names or addresses of devices
- "Detailed log" in the settings of the plugin: for every device of the PC, which driver took it and what it answered, or why none did. For reports of devices that aren't found

## 0.11.1-beta (30 December 2026)

### Battery Monitor plugin 0.2.0-alpha

- A new style for an icon: the symbol of the device and a battery with the number inside
- In the styles with a battery, it can stand up instead of lying down: choose it under the colors of the icon
- With more than one display, each icon can be on all of them, on one, or on the ones you choose: the list is in the card of the icon. An icon whose displays aren't connected comes back with them
- The preview of "Battery with the number inside" no longer shows a symbol, which the icon on the taskbar doesn't have

### Widgets plugin 0.2.0-alpha

- The icon on the taskbar can be hidden: Control Panel > Rustify My Windows > Plugins > Widgets > Settings
- "Add or change widgets", a new button there beside Settings, adds, changes and removes widgets without the icon

### Google Calendar plugin 0.3.2

- An account that was signed in without ticking the calendar permission on Google's page was missing from the calendar, and nothing said why. Now signing in says so, and an account that is already like that shows a notification: sign in again and tick the box

### Rusty Explorer 0.8.1-beta

- Calendar: "Add a calendar or account" > "Add an account" lists the calendar services you have (Google, Microsoft) and opens the browser to sign in at once
- Calendar: an account that is signed in but gives no calendars is in that menu too, to sign in again
- Calendar: with several accounts, an event has one list for the account and another for its calendars, instead of a single long one
- Draws the new icons of Battery Monitor, on the displays chosen for each
- On a taskbar at the side of the screen, an icon with a symbol and a battery has one under the other when both don't fit

## 0.11.0-beta (30 December 2026)

### Rusty Explorer 0.8.0-beta

- Live notifications: a card stays on the screen while something is going on, with its progress, its time and its buttons. File transfers (while their window is closed or minimized) and focus sessions have one, and plugins and other programs can show theirs
- Live notifications: drag a card to put it anywhere on any display. It sticks to the edges when it is close; hold Ctrl to leave it exactly where you want. It appears there again the next time
- Live notifications: dismiss one with its X, or right-click it to turn off the ones of its app. Where they appear, and which, is in Control Panel > Rustify My Windows > Notifications
- What stays on the screen (pinned panels, the calendar, widgets, live notifications) also sticks beside the others, with the same gap and in line with them. Hold Ctrl to leave it exactly where you want
- Panels of plugins can be pinned: they stay on the screen when you click somewhere else, and after a restart. Drag one by its top to put it anywhere, as with the cards
- File manager: sorted by date, folders and files are mixed, so the newest is always first. To have the folders first as before, use the Sort menu, or Control Panel > Rustify My Windows > Folder Options
- Taskbar: apps can show their own badge on their button, such as the number of unread messages in Discord, and their progress, such as a download in the browser
- Taskbar: apps from the Store show their badge too (messages in Phone Link, tasks in To Do), also while they are pinned and closed
- Taskbar: the icons beside the clock (volume, network, the ones of plugins...) can be dragged to the left of the hidden icons
- Calendar: the pin in the panel of the clock keeps the calendar on the screen, where you drag it. It shows only the month, or the month with the events of the day you click under it: the list button or a right-click changes it. Drag a corner to make it larger or smaller
- Taskbar: right-click an app for its jump list: recent and pinned files, its own categories and its tasks, such as "New window". "Keep in this list" pins a file there. The menu has icons now
- Taskbar: the preview of a window has the buttons its app gives it (play, pause, next), and an app with tabs can show a preview for each one
- Notifications: the ones of modern apps, with their picture, progress, buttons and answers, appear as our own pop-ups and stay in the notification center. They follow Do not disturb and the settings of each app
- Taskbar: an app that asks for attention has a soft red button with a bright bar, instead of a flat orange one
- Taskbar: the first time Rusty Explorer starts, it keeps the apps you had pinned to the Windows taskbar and which icons are shown or hidden near the clock. If you already use it and have no pinned apps, they come with this update
- Taskbar: the icons near the clock keep their place when their app is updated. Control Panel > Rustify My Windows > Taskbar can import from Windows at any time which icons were shown, which were in the hidden icons menu and their order, and, apart, the pinned apps
- Right-click menu: what your programs add to the Windows menu (WinDirStat, 7-Zip, WinRAR, Visual Studio Code, Windows Terminal...) can be added to ours: "Customize this menu" > "Add from a program". Take a program's whole submenu, or only one of its commands
- Network: the network locations and FTP sites you had saved in Windows are added to the Network section once (FTP passwords have to be typed again). Drives with a letter were there already
- This PC: its right-click menu has Properties, which opens Settings > System > About
- Open and Save As dialogs: in some apps, such as the Claude app, the Windows dialog could be seen together with ours, and ours opened in Documents when the app's folder was the Desktop
- Start: a search with a typo finds what you meant ("conrtol" suggests Control Panel)
- Run (Win+R) opens in the bottom left corner, as in Windows, and its arrow lists what you ran before, also from before a restart. The first time it has the list of Windows' own Run. Folder Options > "Clear File Explorer history" forgets it

### Every app and plugin

- In your language: Spanish, Portuguese (Brazil), French, German, Italian and Simplified Chinese, besides English. They follow the language of Windows; Control Panel > Rustify My Windows > Language changes it
- The translations were made by a machine. Corrections are welcome, and other languages can be added with plain text files: see docs/translating.md on GitHub

### Phone Link plugin 0.1.0-alpha (new)

- Your phone in a panel with an icon on the taskbar, like the one Windows shows beside its Start menu: battery and connection, messages, calls, sending files and what is recent. A click opens it in Phone Link
- It can be pinned to the screen, and what is recent can be hidden
- It needs Microsoft's Phone Link app, with your phone linked in it. Tick the plugin in the installer or get it in the Plugin store

### Battery Monitor plugin 0.1.0-alpha (new)

- The batteries of your wireless mice, keyboards, headsets and controllers on the taskbar: one icon for all of them, or one for each device with its symbol. Add as many as you want
- Each icon has its own style (a thin bar, a battery with the number inside, a ring...) and colors. A click opens a panel with the details, which can be pinned to the screen
- Its own window has every device, to rename or hide them and to choose when to warn, and the icons
- Each icon can be at the left of the hidden icons: with its switch in that window, or dragging it there
- Tick it in the installer or get it in the Plugin store

### Widgets plugin 0.1.0-alpha (new)

- Small windows that stay on your screen, like the gadgets of Windows 7: Clock, CPU Meter, GPU Meter, Weather and Picture Puzzle. Add them with the icon on the taskbar, as many of each as you want, and drag them anywhere
- Clock: a dial, digits or both, with the time of any time zone. Weather: type your place in the plugin's settings; it comes from Open-Meteo.com. Picture Puzzle: the picture on your desktop, the ones that come with Windows, ten animals, three painted ones or one of yours, with 3, 4 or 5 tiles a side
- CPU Meter: the processor, and the memory with a needle for what is in use, what is committed and, in a virtual machine, what the host has given it
- GPU Meter: how busy the graphics card is, its memory, temperature, clock and power. With several cards, right-click it to choose one
- Drag a corner of a widget to make it larger or smaller
- Right-click one for its options, its size, and whether it stays on top of the other windows
- Tick it in the installer or get it in the Plugin store

### Voicemeeter plugin 0.2.0-alpha

- Its own panel can be pinned to the screen
- Inputs and buses are two tabs now, so the panel is much narrower, and there is room for the names of the output devices

### Rusty Camera 0.5.0-alpha

- While it records, a live notification shows the time and a Stop button

### Google Calendar, Microsoft Calendar, Google Drive and OneDrive plugins 0.3.1

- Translated, as everything else

### Task Manager 0.9.1-beta, Paint, Photos and Calculator 0.4.1-alpha, Notepad 0.1.1-alpha, OneDrive Sync 0.3.1-alpha

- Crash logs: crashes inside Windows or a driver are written to `crash.log` too, with where they happened. Until now many left nothing. Rusty Camera has this as well
- Task Manager: `last-run.log`, next to its settings, says how far it got when it started, for the crashes that nothing can catch
- Task Manager: it opens even when another copy of it hangs, and "Restart as administrator" no longer can leave you with none open
- Tidied up the code that draws with the graphics card; nothing changes in how the apps look or work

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
