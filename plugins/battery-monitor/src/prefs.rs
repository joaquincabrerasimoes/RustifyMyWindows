//! Choices of the user that a driver reads while it works.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static G435_DURING_AUDIO: AtomicBool = AtomicBool::new(false);

/// Logitech G435: read it also while it plays, which some headsets answer with a short noise.
pub fn g435_read_during_audio() -> bool {
    G435_DURING_AUDIO.load(Relaxed)
}
pub fn set_g435_read_during_audio(on: bool) {
    G435_DURING_AUDIO.store(on, Relaxed);
}
