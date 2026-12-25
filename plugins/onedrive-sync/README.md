# OneDrive Sync

A plugin for Rusty Explorer that keeps a folder equal to OneDrive, both ways, without Microsoft's
OneDrive app: for Windows installations that don't have it, such as tiny11. (With the app installed,
use the [OneDrive](../onedrive) plugin instead: it shows what the app does.)

## Setting it up

1. Get an application (client) ID from Microsoft: [docs/plugins.md](../../docs/plugins.md#microsoft-microsoft-calendar-and-onedrive-sync-plugins).
2. In Rusty Explorer, Control Panel > Rusty Explorer > Plugins > OneDrive Sync: paste it in *Application (client) ID*.
3. Choose the folder (`%USERPROFILE%\OneDrive` if you don't) and, for a large OneDrive, which
   folders to sync.
4. *Sign in to OneDrive*. The sync starts by itself, and with Windows from then on.

## Online-only files

Files that are only in OneDrive are in the folder too, with their name, size and date and a cloud on
the icon, but take no space. Opening one, in any program, downloads it. From the right-click menu:

- **Always keep on this device** downloads the files, or all of a folder and what is added to it later.
- **Free up space** makes them online-only again.

The Status column shows which is which. An online-only file needs this plugin running and a
connection to open. **Before uninstalling the plugin**, turn off *Online-only files* in its settings
and let it download everything: afterwards nothing can open the files that are still online-only.

This uses Windows' cloud files driver (`cldflt.sys`) and an NTFS drive. Where they are missing, as
in some stripped-down Windows, everything is downloaded instead, and the plugin's status says so. The
installer offers to repair the driver (`rustify-my-windows.exe --cloud-files`).

## What it does

- Local changes are uploaded within seconds; OneDrive is asked for changes every minute.
- New, changed, renamed, moved and deleted files and folders, in both directions. Large files are
  sent in pieces, four files at a time.
- A file changed on both sides is kept twice: OneDrive's version keeps the name, this PC's gets the
  PC's name added (`report-MYPC.docx`).
- A file deleted on one side and changed on the other is kept.
- Deleted files go to the Recycle Bin here (online-only ones are just removed), and to OneDrive's recycle bin there. When more than 50
  items and a third of everything would be deleted, or the folder is suddenly empty, it stops and
  asks: *Allow the waiting deletions*, or *Start over* to copy them back.
- It leaves 1 GB of the disk free.

## What it doesn't

- Shared folders added to your OneDrive, SharePoint libraries, OneNote notebooks.
- Temporary files (`*.tmp`, `~$*`), `desktop.ini`, `thumbs.db`, links and junctions.
- Permissions, attributes (except keep on this device / free up space) and alternate data streams.
- Resuming an upload that was cut by closing Windows: that file starts again.

## Files

In `%LOCALAPPDATA%\RustyExplorer\plugin-data\onedrive-sync\`: `state.jsonl` (what was synced),
`status.json` (what the plugin is doing), `deleted\` (deleted files whose path is too long for the
Recycle Bin). The sign-in is kept encrypted by Rusty Explorer. The log is Rusty Explorer's.
