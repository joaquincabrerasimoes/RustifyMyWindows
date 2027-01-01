# OneDrive Sync

[Español](es/onedrive-sync.md) · [Index](README.md)

Adds a synced OneDrive folder to the sidebar and Status column; it syncs both ways without the OneDrive app.

## Where you see it

The synced folder is in the sidebar of the file manager, marked 1. Inside of it, Details view has the Status column, marked 2. Its cloud icon near the clock opens sync activity.

![File manager with the synced folder in the sidebar and the Status column](images/onedrive-sync.jpg)

## What you can do

Sign in on the Plugins page, then open the synced folder. In its right-click menu, choose Always keep on this device or Free up space for a file.

## Settings

- **Sign in to OneDrive**: Opens Microsoft sign-in in your browser; sync starts after you grant access.
- **Account**: Filled in when you sign in.
- **Folder**: The folder on this PC to keep in sync. What is already in it is merged with OneDrive.
- **Online-only files**: Files take no space until you open them. Turn it off to download everything (do that too before you uninstall).
- **Only these folders**: Empty syncs everything. Otherwise OneDrive folders separated by ; for example Documents;Pictures\2026
- **Leave out these folders**: OneDrive folders to not sync, separated by ;
- **Files at the same time**: How many files are sent and received at once, 1 to 32. More is faster with many small files; OneDrive slows everyone down who asks for too much.
- **Sync now**: Checks OneDrive for changes immediately.
- **Pause or resume**: Stops or continues transfers without removing local files.
- **Show problems**: Opens the list of files that could not sync.
- **Allow the waiting deletions**: Sync stops and asks before it deletes a large part of your files on either side.
- **Start over**: Compares the folder with OneDrive again. Deletes nothing: what is missing on one side is copied back from the other.
- **Sign out**: The local files stay.
- **Application (client) ID**: Leave empty to use the built-in one. To use your own Microsoft Entra app, add the redirect URI http://localhost (docs/plugins.md).

## What it needs

A Microsoft account and a local NTFS folder. The release includes an application ID; your own ID is optional. Online-only files also need the Windows cloud files driver.

## Data and privacy

It reads the chosen folder and talks to Microsoft Graph. Changed files and deletions go to OneDrive. `%LOCALAPPDATA%\RustyExplorer\plugin-data\onedrive-sync\` keeps `state.jsonl`, `status.json` and `recent.json`; Rusty Explorer encrypts the sign-in.

## If something goes wrong

If online-only files do not open, check the connection and that the plugin is running. Before removing it, turn off Online-only files and wait for downloads.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [OneDrive Sync](../../plugins/onedrive-sync/src/main.rs)
