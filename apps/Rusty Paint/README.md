# Rusty Paint

A replacement for Paint with layers and transparency, written in Rust with no crates (Windows' own image codecs, called directly).

- **Undo (Ctrl+Z) and redo (Ctrl+Y or Ctrl+Shift+Z) for everything**: strokes, selections, text, layers, canvas size. As many steps as fit in a share of the memory.
- **Tools**: pencil, brush, eraser, fill with tolerance, colour picker, text (font, size, bold, italic, editable until it is placed), line, arrow, curve, rectangle, rounded rectangle, ellipse and polygon, with outline and fill. Rectangle and free-form selection: move, copy, resize, delete, with or without the background colour.
- **Colours**: two colours with opacity, a palette, your own colours and the last ones used.
- **Layers**: add, duplicate, delete, drag to reorder, show and hide, opacity, 20 blend modes, rename, merge down, flatten. Transparent areas show a checkerboard.
- **Picture**: resize and skew, canvas size, crop, rotate by 90 degrees, flip, invert colours.
- **Opens** every format Windows has a codec for (PNG, JPEG, BMP, GIF, TIFF, ICO, DDS, and WebP, HEIC, AVIF, camera RAW with their extensions) and OpenRaster. Photos are turned the way the camera was held.
- **Saves** OpenRaster (`.ora`, which keeps the layers and also opens in Krita, GIMP and MyPaint), PNG, JPEG, BMP, GIF and TIFF. Before saving in a format that can't keep layers or transparency it says so, and only the saved copy is merged.
- **Careful with your files**: a file is replaced only once the new one is written whole and read back. Unsaved changes are asked about when closing, and copied about every 20 seconds, to recover them after a crash.

`rusty-paint.exe [file]` opens a file; files can also be dropped on the window.

| Keys | |
|---|---|
| Ctrl+N, O, S, Shift+S, P | New, open, save, save as, print |
| Ctrl+Z, Y | Undo, redo |
| Ctrl+A, C, X, V, Delete, Esc | Select all, copy, cut, paste, delete, place the selection |
| Ctrl+E, W, R | Canvas size, resize and skew, rulers |
| Ctrl+wheel, F11 | Zoom, full screen |

Settings are in `%APPDATA%\RustyPaint\settings.ini`, pictures kept for recovery in `%LOCALAPPDATA%\RustyPaint\recovery`; a crash is written to `crash.log` next to the settings.

`src/doc.rs` has the picture, its layers and the undo history, `src/ops.rs` the operations, `src/ora.rs` and `src/zip.rs` OpenRaster, `src/wic.rs` the image codecs, `src/files.rs` opening, saving and recovery, `src/ui.rs` and `src/draw.rs` the window. `--screenshot out.png` draws the window into a file.
