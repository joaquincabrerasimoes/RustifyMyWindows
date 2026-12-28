# Rusty Notepad

The classic Notepad, written in Rust with no crates: one small program that opens at once, around Windows' own text control.

- Everything of the old Notepad: New, New Window, Open, Save, Save As with the encoding, Page Setup with header and footer, Print, Undo, Cut, Copy, Paste, Delete, Search with Bing, Find, Find Next and Previous, Replace, Go To, Select All, Time/Date, Word Wrap, Font, Zoom and the status bar. A file whose first line is `.LOG` gets the time and date at its end each time it is opened.
- Undo and Redo of every change, not just the last one. Replace All is a single step.
- ANSI, UTF-8 (with or without BOM) and UTF-16 (LE and BE), and Windows, Unix and Macintosh line endings, which are kept as they are in the file. It says so before a save would lose characters, or damage a file that isn't text.
- A file is replaced only when the new one was written whole.
- **Tabs**, for those who want them: View > Tabs, or Control Panel > Rusty Explorer > Rusty Notepad. They are off at first. With them on, files open in the window that is already there.
- Follows the light or dark mode of Windows.

## Keyboard

Those of the old Notepad, and Ctrl+Y or Ctrl+Shift+Z (redo), Ctrl+Backspace (erase a word), Ctrl and the wheel (zoom). With tabs: Ctrl+N or Ctrl+T (new), Ctrl+Tab and Ctrl+Shift+Tab (next, previous), Ctrl+W or the middle button (close); drag them to change their order.

## Command line

`rusty-notepad.exe [/a | /w] [file]` opens a file (`/a`: as ANSI, `/w`: as UTF-16), `/p file` prints it, `/pt file printer` prints it on that printer. The installer runs `--install` and `--uninstall` (as administrator), which offer it in Open with and Settings > Default apps. `--screenshot out.bmp [--tabs] [--wrap] [--light | --dark] [--find | --replace] [file...]` draws its window outside of the screen, for development.

Settings are in `%APPDATA%\RustyNotepad\settings.ini`; a crash is written to `crash.log` there.
