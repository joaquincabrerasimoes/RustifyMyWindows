# OneDrive

[Español](es/onedrive.md) · [Index](README.md)

Adds OneDrive folders to the file manager sidebar and a Status column showing sync and online-only files.

## Where you see it

Open the file manager. Your OneDrive folders are in the sidebar, marked 1. Inside of them, Details view has the Status column, marked 2.

![File manager with the OneDrive folder in the sidebar and the Status column](images/onedrive.jpg)

## What you can do

Click the OneDrive folder in the sidebar. Choose Details view to read whether each item is online-only, syncing or kept on this device.

## Settings

- **Status column**: Show the sync state of files in OneDrive folders.

## What it needs

The Microsoft OneDrive app, signed in.

## What it does not do

It shows OneDrive status; it does not sync files itself.

## Data and privacy

It reads the local cloud app and its file status. No files are uploaded by this plugin; the cloud app handles syncing.

## If something goes wrong

If the folder is missing, sign in to the OneDrive app and let it create its local folder.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [OneDrive](../../plugins/onedrive/src/lib.rs)
