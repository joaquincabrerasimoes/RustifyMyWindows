# Rusty Explorer

[Español](es/rusty-explorer.md) · [Index](README.md)

Shows a new taskbar, desktop and file manager when you sign in; includes Start, panels, snapping and Control Panel.

## Where you see it

This example shows the file manager window.

![Off-screen Rusty Explorer window with sample data](images/rusty-explorer.jpg)

## What you can do

Open a folder to use the sidebar and file views. Click Start to open apps or click the volume, network or clock icons for their panels.

## Settings

It has no separate app settings page.

## What it does not do

It does not modify explorer.exe; the installer selects it as the sign-in shell.

## Data and privacy

It reads the folders, windows and settings used by its taskbar, desktop and file manager. Its settings are kept in config.ini. Its logs are under %LOCALAPPDATA%\RustyExplorer\logs.

## If something goes wrong

If the shell fails to start repeatedly, its guardian returns Windows Explorer at sign-in.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Apps and choose Uninstall. You are asked whether to keep its settings and data, or delete them. Without Rusty Explorer, open the Rustify My Windows installer, untick this app and apply the change; that keeps its settings.

Source: [Rusty Explorer](../../apps/Rusty%20Explorer/README.md)
