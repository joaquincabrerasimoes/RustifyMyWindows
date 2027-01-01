# Rusty Shell

[Español](es/rusty-shell.md) · [Index](README.md)

Runs behind Rusty Explorer to open Windows apps and provide Alt+Tab, Win+Tab, desktops and Win+V; experimental.

## Where you see it

It runs behind Rusty Explorer, so it has no separate window. Its visible changes include Alt+Tab, Win+Tab and Win+V.

## What you can do

Use Alt+Tab to switch windows, Win+Tab for desktops and Win+V for clipboard history when Rusty Shell is enabled.

## Settings

It has no separate app settings page.

## What it needs

Rusty Explorer and a supported Windows 11 build; this app is experimental.

## What it does not do

The emoji panel (Win+.) and dictation (Win+H) are not part of it: Rusty Explorer has its own.

## Data and privacy

It reads Windows app, window and clipboard state for the shortcuts it provides. It logs errors with numbers in rusty-shell.log; it is part of the local shell.

## If something goes wrong

It is experimental; if it fails, Rusty Explorer returns to the Microsoft app host.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Apps and choose Uninstall. You are asked whether to keep its settings and data, or delete them. Without Rusty Explorer, open the Rustify My Windows installer, untick this app and apply the change; that keeps its settings.

Source: [Rusty Shell](../../apps/Rusty%20Shell/src/serve.rs)
