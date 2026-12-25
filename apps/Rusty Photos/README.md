# Rusty Photos

A replacement for the Windows Photos app, written in Rust with no crates (WIC and Media Foundation, called directly).

**Viewer.** `rusty-photos.exe <file>` opens a picture and moves through the others of its folder, in Explorer's order.

- Arrow keys, on-screen arrows and a filmstrip; the wheel zooms to the pointer, dragging moves the picture, a double click or `0` switches between fitted and actual size.
- Full screen (F11), slideshow (F5), turn (Ctrl+R), copy (Ctrl+C), print (Ctrl+P), delete to the Recycle Bin after asking (Del), favorite (F), information with the camera's data (I).
- A turned JPEG can be saved without compressing it again: only its orientation mark changes.
- Animated GIFs and videos play in the window.

**Gallery.** `rusty-photos.exe` shows the Pictures folder and the folders you add, by date taken; `rusty-photos.exe <folder>` shows that folder.

- Folders and favorites on the left, search by name, sorting, thumbnail sizes.
- Select several with Ctrl, Shift or the check marks, to copy, delete or mark them as favorites.

**Editor** (Ctrl+E). Crop (free or a fixed shape), straighten, turn, flip, eight adjustments, seven filters, pen, highlighter and eraser, with undo and redo. *Save a copy* is the default. *Replace the original* asks first, and the file is replaced only once the new one was written and read back.

**Formats.** BMP, PNG, JPEG, GIF, TIFF, ICO and JPEG XR. WebP, HEIC, AVIF, JPEG XL and camera RAW open when Windows has the codec; when it doesn't, the app names the one to get. The editor writes JPEG, PNG, TIFF and BMP.

Limits: pictures over 64 megapixels are shown reduced, and the editor takes up to 120 megapixels.

The installer adds it to *Settings > Default apps*. Only you can make it the default there: Windows doesn't let programs do it.

`src/wic.rs` reads and writes pictures, `src/work.rs` has the threads, `src/library.rs` the gallery's files, `src/edit.rs` the editor's calculations, `src/video.rs` the video player, `src/ui.rs` and `src/ui/` the window. `--screenshot out.png [--theme dark] [--dpi 144] [--size 1200x800] [--edit --tab 0-3] <file or folder>` draws the window to a PNG without showing it.

Settings, favorites and added folders are in `%APPDATA%\RustyPhotos`; a crash is written to `crash.log` there.
