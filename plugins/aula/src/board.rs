//! The messages of the keyboards with a SinoWealth chip, over the cable: a feature report of 520 bytes,
//! `06 <command> <layer> 00 01 00 <length, low byte first> <data>`. To read, the question is written and the answer read;
//! it starts with the same 8 bytes.
//!
//! Only the commands named here are ever sent, and only to the ids in `MODELS`: other keyboards with this chip understand
//! the same bytes as something else, and some don't start again after it.

use crate::gear::Fail;
use crate::hid::{self, Coll, Dev};

const MAKER: u16 = 0x258A;
/// F75, F87 Pro, F99, F99 Pro and F108 have the same id. (Not 0049, the F3261.)
const MODELS: [u16; 1] = [0x010C];
/// The receiver of the same keyboards, and its page.
const RECEIVER: (u16, u16, u16) = (0x3554, 0xFA09, 0xFF02);
const REPORT: usize = 520;
const HEAD: usize = 8;

/// A part of its memory: command to write, command to read, bytes.
#[derive(Clone, Copy)]
pub struct Part(u8, u8, usize);
pub const CONFIG: Part = Part(0x04, 0x84, 128);
/// Seven colors for each effect.
pub const COLORS: Part = Part(0x0A, 0x8A, 512);
/// The color of each key: all the reds, all the greens, all the blues.
pub const KEYS: Part = Part(0x06, 0x86, 384);
/// What each key does, 4 bytes for each. (The third byte of the message is the layer: 0, the keys without Fn. The others
/// have never been checked, and are never asked for.)
pub const KEYMAP: Part = Part(0x03, 0x83, 512);
/// From a color of a key to the next one of the same key.
pub const PLANE: usize = 126;

fn message(command: u8, n: usize) -> Vec<u8> {
    let mut m = vec![0u8; REPORT];
    m[..HEAD].copy_from_slice(&[6, command, 0, 0, 1, 0, n as u8, (n >> 8) as u8]);
    m
}

pub struct Board(Dev);
impl Board {
    /// (Never over Bluetooth: it stops answering.)
    pub fn find() -> Option<Board> {
        let ours = |c: &Coll| MODELS.contains(&c.pid) && !c.bluetooth && c.page >= 0xFF00 && c.feature as usize >= REPORT;
        hid::list(&[MAKER]).iter().filter(|c| ours(c)).find_map(|c| {
            let b = Board(Dev::open_features(c)?);
            b.read(CONFIG).ok().map(|_| b)
        })
    }
    pub fn read(&self, p: Part) -> Result<Vec<u8>, Fail> {
        let ask = message(p.1, p.2);
        let mut heard = false;
        for _ in 0..4 {
            if !self.0.set_feature(&ask) {
                return Err(Fail::Gone);
            }
            let Some(r) = self.0.get_feature(6) else { continue };
            heard = true;
            if r.len() >= HEAD + p.2 && r[..HEAD] == ask[..HEAD] {
                return Ok(r[HEAD..HEAD + p.2].to_vec());
            }
        }
        Err(if heard { Fail::Refused } else { Fail::Silent })
    }
    fn send(&self, p: Part, data: &[u8]) -> Result<(), Fail> {
        if data.len() != p.2 {
            return Err(Fail::Refused);
        }
        let mut m = message(p.0, p.2);
        m[HEAD..HEAD + p.2].copy_from_slice(data);
        if self.0.set_feature(&m) { Ok(()) } else { Err(Fail::Gone) }
    }
    /// It says yes to everything: only reading it again tells.
    pub fn write(&self, p: Part, data: &[u8]) -> Result<(), Fail> {
        self.send(p, data)?;
        if self.read(p)? == data { Ok(()) } else { Err(Fail::Different) }
    }
    /// The colors of the effects can't be read right after this: the keyboard stays dark until the next change.
    pub fn write_colors(&self, data: &[u8]) -> Result<(), Fail> {
        self.send(COLORS, data)
    }
}
/// Is there a receiver of such a keyboard?
pub fn receiver() -> bool {
    hid::list(&[RECEIVER.0]).iter().any(|c| (c.pid, c.page) == (RECEIVER.1, RECEIVER.2))
}
