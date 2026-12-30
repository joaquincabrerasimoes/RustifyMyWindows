//! A profile as the mouse keeps it: a sector of its memory. What isn't known here stays as it is.
//!
//! ```text
//! 00 ms between reports   01 speed it starts with   02 speed of the shift button   03 five speeds, 16 bits, low byte first
//! 1C seconds to dim       1E seconds to turn off    20 16 buttons of 4 bytes       A0 name, UTF-16
//! D0 two lights of 11 bytes                         last two: CRC of what is before, high byte first
//! ```

use crate::gear::{Fail, Rgb};

pub const SPEEDS: usize = 5;
pub const LIGHTS: usize = 2;
const BUTTONS: usize = 0x20;
const LIGHT: usize = 0xD0;

pub const OFF: u8 = 0;
pub const FIXED: u8 = 1;
pub const CYCLE: u8 = 3;
pub const BREATHING: u8 = 0x0A;

/// What a light does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub mode: u8,
    pub color: Rgb,
    /// Milliseconds of a turn.
    pub period: u16,
    /// Percent.
    pub bright: u8,
}
impl Light {
    /// What follows the effect, in a profile and in the command that shows it. Each effect has its own places.
    pub fn params(&self) -> [u8; 10] {
        let ([r, g, b], [hi, lo], l) = (self.color, self.period.to_be_bytes(), self.bright);
        match self.mode {
            OFF => [0; 10],
            // (it has no brightness: the fourth is how it changes to the color)
            FIXED => [r, g, b, 0, 0, 0, 0, 0, 0, 0],
            CYCLE => [0, 0, 0, 0, 0, hi, lo, l, 0, 0],
            // (the sixth is the shape of the wave)
            _ => [r, g, b, hi, lo, 0, l, 0, 0, 0],
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Profile(pub Vec<u8>);
impl Profile {
    /// None when it isn't what we know: then nothing of it is shown or changed.
    pub fn read(b: Vec<u8>) -> Option<Profile> {
        if !(0xFF..=0x100).contains(&b.len()) {
            return None;
        }
        let p = Profile(b);
        let n = p.0.len();
        let whole = crc(&p.0[..n - 2]).to_be_bytes() == p.0[n - 2..];
        let sane = matches!(p.0[0], 1 | 2 | 4 | 8) && (0..SPEEDS).filter_map(|i| p.speed(i)).all(|s| (50..=32000).contains(&s)) && p.speed(0).is_some();
        (whole && sane).then_some(p)
    }
    /// Ready to be written.
    pub fn sealed(&self) -> Vec<u8> {
        let mut b = self.0.clone();
        let n = b.len();
        let c = crc(&b[..n - 2]).to_be_bytes();
        b[n - 2..].copy_from_slice(&c);
        b
    }
    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }
    fn set_word(&mut self, at: usize, v: u16) {
        self.0[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    pub fn rate(&self) -> u8 {
        self.0[0]
    }
    pub fn set_rate(&mut self, ms: u8) {
        self.0[0] = ms;
    }
    pub fn first_speed(&self) -> usize {
        self.0[1] as usize
    }
    pub fn set_first_speed(&mut self, i: usize) {
        self.0[1] = i as u8;
    }
    pub fn speed(&self, i: usize) -> Option<u16> {
        Some(self.word(3 + 2 * i)).filter(|v| i < SPEEDS && !matches!(v, 0 | 0xFFFF))
    }
    pub fn set_speed(&mut self, i: usize, v: u16) {
        self.set_word(3 + 2 * i, v);
    }
    /// (they are one after the other)
    pub fn speeds(&self) -> usize {
        (0..SPEEDS).take_while(|i| self.speed(*i).is_some()).count()
    }
    pub fn remove_speed(&mut self, i: usize) {
        let n = self.speeds();
        if n < 2 || i >= n {
            return;
        }
        for k in i..n - 1 {
            let next = self.word(3 + 2 * (k + 1));
            self.set_word(3 + 2 * k, next);
        }
        self.set_word(3 + 2 * (n - 1), 0);
        for at in [1, 2] {
            let v = self.0[at] as usize;
            if v < SPEEDS && (v > i || v >= n - 1) {
                self.0[at] = v.saturating_sub(1).min(n - 2) as u8;
            }
        }
    }
    pub fn dims(&self) -> u16 {
        self.word(0x1C)
    }
    pub fn set_dims(&mut self, seconds: u16) {
        self.set_word(0x1C, seconds);
    }
    pub fn turns_off(&self) -> u16 {
        self.word(0x1E)
    }
    pub fn set_turns_off(&mut self, seconds: u16) {
        self.set_word(0x1E, seconds);
    }
    pub fn button(&self, i: usize) -> [u8; 4] {
        let at = BUTTONS + 4 * i;
        [self.0[at], self.0[at + 1], self.0[at + 2], self.0[at + 3]]
    }
    /// Without a left click the PC can hardly be used: the last one can't be given another task.
    pub fn set_button(&mut self, i: usize, to: [u8; 4], buttons: usize) -> Result<(), Fail> {
        let left = |b: [u8; 4]| b == [0x80, 1, 0, 1];
        if left(self.button(i)) && !left(to) && !(0..buttons).any(|k| k != i && left(self.button(k))) {
            return Err(Fail::NoClick);
        }
        self.0[BUTTONS + 4 * i..BUTTONS + 4 * i + 4].copy_from_slice(&to);
        Ok(())
    }
    pub fn name(&self) -> String {
        let w: Vec<u16> = self.0[0xA0..0xD0].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| !matches!(c, 0 | 0xFFFF)).collect();
        String::from_utf16_lossy(&w).trim().to_string()
    }
    pub fn light(&self, i: usize) -> Light {
        let b = &self.0[LIGHT + 11 * i..];
        let (period, bright) = if b[0] == CYCLE { ([b[6], b[7]], b[8]) } else { ([b[4], b[5]], b[7]) };
        // (0 is all of it)
        let bright = if bright == 0 { 100 } else { bright.min(100) };
        Light { mode: if b[0] == 0xFF { OFF } else { b[0] }, color: [b[1], b[2], b[3]], period: u16::from_be_bytes(period), bright }
    }
    pub fn set_light(&mut self, i: usize, l: Light) {
        let b = &mut self.0[LIGHT + 11 * i..LIGHT + 11 * (i + 1)];
        b[0] = l.mode;
        b[1..].copy_from_slice(&l.params());
    }
}

/// CRC-16/CCITT-FALSE.
fn crc(b: &[u8]) -> u16 {
    b.iter().fold(0xFFFF, |c, x| (0..8).fold(c ^ (*x as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Profile {
        let mut b = vec![0u8; 255];
        b[0] = 1;
        for (i, v) in [400u16, 800, 1600].iter().enumerate() {
            b[3 + 2 * i..5 + 2 * i].copy_from_slice(&v.to_le_bytes());
        }
        b[BUTTONS..BUTTONS + 4].copy_from_slice(&[0x80, 1, 0, 1]);
        Profile::read(Profile(b).sealed()).unwrap()
    }
    #[test]
    fn crc_is_the_known_one() {
        assert_eq!(crc(b"123456789"), 0x29B1);
    }
    #[test]
    fn lights_as_a_g903_has_them() {
        let mut p = sample();
        p.set_light(0, Light { mode: BREATHING, color: [0xF8, 0x2F, 0x25], period: 8000, bright: 100 });
        assert_eq!(p.0[LIGHT..LIGHT + 8], [0x0A, 0xF8, 0x2F, 0x25, 0x1F, 0x40, 0, 0x64]);
        assert_eq!(p.light(0).period, 8000);
        p.set_light(1, Light { mode: CYCLE, color: [0; 3], period: 8000, bright: 60 });
        assert_eq!(p.0[LIGHT + 11..LIGHT + 22], [3, 0, 0, 0, 0, 0, 0x1F, 0x40, 60, 0, 0]);
        assert_eq!((p.light(1).period, p.light(1).bright), (8000, 60));
    }
    #[test]
    fn speeds_stay_together() {
        let mut p = sample();
        p.set_first_speed(2);
        p.remove_speed(0);
        assert_eq!((p.speeds(), p.speed(0), p.speed(1), p.first_speed()), (2, Some(800), Some(1600), 1));
    }
    #[test]
    fn a_left_click_stays() {
        let mut p = sample();
        assert!(p.set_button(0, [0xFF; 4], 11).is_err());
        assert!(p.set_button(1, [0x80, 1, 0, 1], 11).is_ok() && p.set_button(0, [0xFF; 4], 11).is_ok());
    }
    #[test]
    fn a_broken_one_is_left_alone() {
        let mut b = sample().0;
        b[9] ^= 1;
        assert!(Profile::read(b).is_none());
    }
}
