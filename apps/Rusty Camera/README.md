# Rusty Camera

A replacement for the Windows Camera app, written in Rust with no crates (Media Foundation and WIC, called directly).

- Photos (JPEG) and videos (MP4: H.264, with AAC sound from the default microphone), saved in `Pictures\Camera Roll`.
- Choice of camera and resolution; cameras plugged in or removed while it runs are noticed.
- Self-timer (2, 5 or 10 seconds), rule-of-thirds grid, mirrored preview (the saved files are never mirrored).
- Space or Enter takes the photo, or starts and stops the video; Esc cancels the timer.

Windows' *Let desktop apps access your camera* (and microphone) privacy settings apply.

`src/mf.rs` has the Media Foundation and WIC calls, `src/camera.rs` the capture thread that owns the camera and writes the files, `src/ui.rs` the window.

Settings are in `%APPDATA%\RustyCamera\settings.ini`; a crash is written to `crash.log` there.
