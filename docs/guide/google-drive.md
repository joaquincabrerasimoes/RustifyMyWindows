# Google Drive

[Español](es/google-drive.md) · [Index](README.md)

Adds My Drive, shared drives and mirrored folders to the sidebar, with a Status column from Google Drive for desktop.

## Where you see it

Your drive, Shared drives and mirrored folders are in the sidebar of the file manager, marked 1. Inside of them, Details view has the Status column, marked 2.

![File manager with Google Drive in the sidebar and the Status column](images/google-drive.jpg)

## What you can do

Click My Drive or a mirrored folder in the sidebar and choose Details view to read Google Drive for desktop’s file status.

## Settings

- **Status column**: Show what Google Drive reports for files in its folders.
- **More Drive folders**: Mirrored folders Rusty Explorer doesn't find by itself, separated by ;

## What it needs

Google Drive for desktop, running and signed in.

## What it does not do

It shows what Google Drive for desktop reports; it does not sync files itself.

## Data and privacy

It reads the local cloud app and its file status. No files are uploaded by this plugin; the cloud app handles syncing.

## If something goes wrong

If a folder is absent, start Google Drive for desktop and check More Drive folders on the Plugins page.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Google Drive](../../plugins/google-drive/src/main.rs)
