# Spotify

[Español](es/spotify.md) · [Index](README.md)

Shows a small Spotify player in the taskbar or on the desktop, with cover art and playback controls.

## Where you see it

The taskbar strip is marked 1. Click it for the larger panel at 2. The player that can stay on the desktop is marked 3.

![Spotify strip at 1, larger panel at 2 and desktop player at 3](images/spotify.jpg)

## What you can do

Start a track in Spotify. Click the taskbar player, then use the previous, pause or next buttons in the larger player.

## Settings

- **Inside the taskbar**: Click it for a larger player. While Spotify isn't open, or there is no room for it, the player is an icon. On a taskbar at the left or right of the screen it is always an icon.
- **Icon**: On the taskbar.
- **Player on the screen**: It stays where you drag it, and its corners change its size.
- **Colors of the player on the screen**: Choose from Always dark, The colors of Windows.

## What it needs

Spotify playing through a Windows media session.

## What it does not do

It controls Spotify through the Windows media session; it does not sign you in or manage playlists.

## Data and privacy

It reads Spotify’s Windows media session, including the title, artist and cover supplied there. It sends playback button presses back through that session and keeps its display scale in the plugin data folder. It does not contact Spotify’s servers directly.

## If something goes wrong

If the player shows no track, play something in the Spotify desktop app and check that Windows has its media session.

## How to remove it

Open Control Panel > Rustify My Windows > Store > Plugins and choose Uninstall. You are asked whether to keep its settings and data, or delete them. You can also turn it off on the Plugins page.

Source: [Spotify](../../plugins/spotify/src/main.rs)
