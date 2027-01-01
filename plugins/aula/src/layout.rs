//! Where the keys of each model are, and which place each has in the tables of the keyboard: column * 6 + row.
//!
//! A row is written as its keys from the left, 1 wide: `_0.5` leaves room, `@15.1` goes there, `Tab*1.5` is wider and
//! `n+/2` is higher. L and R are the left and right ones; `n` is the number pad.

#[derive(Clone, Debug)]
pub struct Key {
    pub name: &'static str,
    /// Left, top, width, height; a key is 1 wide.
    pub at: [f32; 4],
    /// In the tables. None: it has no light.
    pub place: Option<usize>,
}
#[derive(Clone)]
pub struct Layout {
    pub name: &'static str,
    pub keys: Vec<Key>,
    pub brightest: u8,
}
impl Layout {
    pub fn width(&self) -> f32 {
        self.keys.iter().map(|k| k.at[0] + k.at[2]).fold(0.0, f32::max)
    }
}

const LETTERS: [&str; 4] = [
    "~ 1 2 3 4 5 6 7 8 9 0 - = Backspace*2",
    "Tab*1.5 Q W E R T Y U I O P [ ] \\*1.5",
    "Caps*1.75 A S D F G H J K L ; ' Enter*2.25",
    "LShift*2.25 Z X C V B N M , . /",
];
const F75: [&str; 6] = [
    "Esc _0.5 F1 F2 F3 F4 _0.25 F5 F6 F7 F8 _0.25 F9 F10 F11 F12 @15.1 knob",
    "@15.25 Delete",
    "@15.25 PgUp",
    "@15.25 PgDn",
    "RShift*1.75 @14.25 Up End",
    "LCtrl*1.25 LWin*1.25 LAlt*1.25 Space*6.25 Fn*1.25 RCtrl*1.25 @13.25 Left Down Right",
];
const F87_PRO: [&str; 6] = [
    "Esc _0.5 F1 F2 F3 F4 _0.25 F5 F6 F7 F8 _0.25 F9 F10 F11 F12 _0.25 PrtSc ScrLk Pause",
    "@15.5 Insert Home PgUp",
    "@15.5 Delete End PgDn",
    "",
    "RShift*2.75 @16.5 Up",
    "LCtrl*1.25 LWin*1.25 LAlt*1.25 Space*6.25 RAlt Fn RCtrl*1.25 @15.5 Left Down Right",
];
const F99: [&str; 6] = [
    "Esc _0.5 F1 F2 F3 F4 _0.25 F5 F6 F7 F8 _0.25 F9 F10 F11 F12 _0.5 Delete _0.5 Home End PgUp PgDn",
    "@16.9 Num n/ n* n-",
    "@16.9 n7 n8 n9 n+/2",
    "@16.9 n4 n5 n6",
    "RShift*1.65 @14.9 Up @16.9 n1 n2 n3 nEnter/2",
    "LCtrl*1.25 LWin*1.25 LAlt*1.25 Space*6.25 RAlt Fn RCtrl*1.25 @13.9 Left Down Right @16.9 n0*2 n.",
];
const F99_PRO: [&str; 6] = [
    "Esc _1 F1 F2 F3 F4 _0.45 F5 F6 F7 F8 _0.45 F9 F10 F11 F12 _0.2 Delete _0.2 ScrLk Calc @19.1 knob",
    "@15.1 Home @16.3 Num n/ n* n-",
    "@15.1 PgUp @16.3 n7 n8 n9 n+/2",
    "@15.1 PgDn @16.3 n4 n5 n6",
    "RShift*1.65 @13.9 Up @16.3 n1 n2 n3 nEnter/2",
    "LCtrl*1.25 LWin*1.25 LAlt*1.25 Space*6.25 RAlt Fn @12.95 Left Down Right @16.3 n0*2 n.",
];
const F108: [&str; 6] = [
    "Esc _1 F1 F2 F3 F4 _0.5 F5 F6 F7 F8 _0.5 F9 F10 F11 F12 _0.25 PrtSc ScrLk Pause",
    "@15.5 Insert Home PgUp @19 Num n/ n* n-",
    "@15.5 Delete End PgDn @19 n7 n8 n9 n+/2",
    "@19 n4 n5 n6",
    "RShift*2.75 @16.5 Up @19 n1 n2 n3 nEnter/2",
    "LCtrl*1.25 LWin*1.25 LAlt*1.25 Space*6.25 RAlt*1.25 RWin*1.25 Fn*1.25 RCtrl*1.25 @15.5 Left Down Right @19 n0*2 n.",
];

/// Their places, column by column of six; `_` has no key. Of a real F99 Pro, and of AULA's own files of the F99.
const PLACES_PRO: &str = "Esc ~ Tab Caps LShift LCtrl  _ 1 Q A Z LWin  F1 2 W S X LAlt  F2 3 E D C _  F3 4 R F V _  F4 5 T G B Space  F5 6 Y H N _  \
    F6 7 U J M _  F7 8 I K , RAlt  F8 9 O L . Fn  F9 0 P ; / _  F10 - [ ' _ _  F11 = ] _ _ _  F12 Backspace \\ Enter RShift Left  \
    Delete Home PgUp PgDn Up Down  ScrLk Num n7 n4 n1 Right  Calc n/ n8 n5 n2 n0  _ n* n9 n6 n3 n.  _ n- n+ _ nEnter _";
const PLACES_F99: &str = "Esc ~ Tab Caps LShift LCtrl  F1 1 Q A Z LWin  F2 2 W S X LAlt  F3 3 E D C _  F4 4 R F V _  F5 5 T G B Space  F6 6 Y H N _  \
    F7 7 U J M _  F8 8 I K , RAlt  F9 9 O L . Fn  F10 0 P ; / RCtrl  F11 - [ ' _ _  F12 = ] _ _ _  Delete Backspace \\ Enter RShift Left  \
    _ _ _ _ Up Down  Home Num n7 n4 n1 Right  End n/ n8 n5 n2 n0  PgUp n* n9 n6 n3 n.  PgDn n- n+ _ nEnter _";

/// What the keyboard has for a key that does what it says: type, modifier, high byte, HID usage.
fn does(name: &str) -> Option<[u8; 4]> {
    const NAMES: [(&str, u8); 57] = [
        ("Esc", 0x29), ("~", 0x35), ("-", 0x2D), ("=", 0x2E), ("Backspace", 0x2A), ("Tab", 0x2B), ("[", 0x2F), ("]", 0x30), ("\\", 0x31), ("Caps", 0x39), (";", 0x33), ("'", 0x34),
        ("Enter", 0x28), (",", 0x36), (".", 0x37), ("/", 0x38), ("Space", 0x2C), ("PrtSc", 0x46), ("ScrLk", 0x47), ("Pause", 0x48), ("Insert", 0x49), ("Home", 0x4A), ("PgUp", 0x4B),
        ("Delete", 0x4C), ("End", 0x4D), ("PgDn", 0x4E), ("Right", 0x4F), ("Left", 0x50), ("Down", 0x51), ("Up", 0x52), ("Num", 0x53), ("n/", 0x54), ("n*", 0x55), ("n-", 0x56),
        ("n+", 0x57), ("nEnter", 0x58), ("n1", 0x59), ("n2", 0x5A), ("n3", 0x5B), ("n4", 0x5C), ("n5", 0x5D), ("n6", 0x5E), ("n7", 0x5F), ("n8", 0x60), ("n9", 0x61), ("n0", 0x62),
        ("n.", 0x63), ("0", 0x27), ("F1", 0x3A), ("F2", 0x3B), ("F3", 0x3C), ("F4", 0x3D), ("F5", 0x3E), ("F6", 0x3F), ("F7", 0x40), ("F8", 0x41), ("F9", 0x42),
    ];
    const MODIFIERS: [&str; 8] = ["LCtrl", "LShift", "LAlt", "LWin", "RCtrl", "RShift", "RAlt", "RWin"];
    if let Some(i) = MODIFIERS.iter().position(|m| *m == name) {
        return Some([0, 1 << i, 0, 0]);
    }
    let usage = match (name, name.as_bytes()) {
        ("Fn", _) => return Some([0x0D, 0, 0, 0]),
        ("Calc", _) => return Some([2, 0, 1, 0x92]),
        ("F10", _) => 0x43,
        ("F11", _) => 0x44,
        ("F12", _) => 0x45,
        (_, [c @ b'A'..=b'Z']) => 0x04 + c - b'A',
        (_, [c @ b'1'..=b'9']) => 0x1E + c - b'1',
        _ => NAMES.iter().find(|n| n.0 == name)?.1,
    };
    Some([0, 0, 0, usage])
}

fn build(name: &'static str, rows: &[&'static str; 6], places: Option<&'static str>, brightest: u8) -> Layout {
    let mut keys = vec![];
    for (y, row) in rows.iter().enumerate() {
        let mut x = 0.0;
        // (the letters are the same on all of them)
        let start = if (1..5).contains(&y) { LETTERS[y - 1] } else { "" };
        for word in start.split_whitespace().chain(row.split_whitespace()) {
            let number = |s: &str| s.parse::<f32>().unwrap_or(1.0);
            if let Some(n) = word.strip_prefix('_') {
                x += number(n);
                continue;
            }
            if let Some(n) = word.strip_prefix('@') {
                x = number(n);
                continue;
            }
            // (the keys `n*` and `n/` have no size after them)
            let size = |mark: char| word.split_once(mark).filter(|(a, b)| !a.is_empty() && *a != "n" && !b.is_empty());
            let (name, w, h) = match (size('*'), size('/')) {
                (Some((a, b)), _) => (a, number(b), 1.0),
                (_, Some((a, b))) => (a, 1.0, number(b)),
                _ => (word, 1.0, 1.0),
            };
            if name == "knob" {
                keys.push(Key { name, at: [x + 0.2, y as f32, 1.0, 1.0], place: None });
                continue;
            }
            let place = places.and_then(|p| p.split_whitespace().position(|k| k == name));
            keys.push(Key { name, at: [x, y as f32, w, h], place });
            x += w;
        }
    }
    Layout { name, keys, brightest }
}

/// What a plain key does, as the keyboard has it: for the list of tasks.
pub fn plain(name: &str) -> Option<[u8; 4]> {
    does(name)
}
/// The name of the key that does this and nothing more.
pub fn key_of(task: [u8; 4]) -> Option<&'static str> {
    PLACES_PRO.split_whitespace().chain(PLACES_F99.split_whitespace()).chain(["PrtSc", "Pause", "Insert", "End", "RCtrl", "RWin"]).find(|n| does(n) == Some(task))
}

/// In the order of the menu to choose one.
pub const MODELS: [&str; 5] = ["AULA F75", "AULA F87 Pro", "AULA F99", "AULA F99 Pro", "AULA F108"];
fn make(model: usize) -> Layout {
    match model {
        0 => build(MODELS[0], &F75, None, 9),
        1 => build(MODELS[1], &F87_PRO, None, 4),
        2 => build(MODELS[2], &F99, Some(PLACES_F99), 4),
        3 => f99_pro(),
        _ => build(MODELS[4], &F108, None, 4),
    }
}

/// Which keyboard it is: they all have the same id. Where the keys are in its table tells, and not which ones there are:
/// all of these have a Pause or an Insert somewhere, some of them without a key of its own for it.
pub fn guess(keymap: &[u8]) -> usize {
    let is = |place: usize, name: &str| does(name).is_some_and(|d| keymap.get(place * 4..place * 4 + 4) == Some(&d[..]));
    let has = |name: &str| does(name).is_some_and(|d| keymap.chunks_exact(4).any(|k| k == d));
    let fits = |places: &str| places.split_whitespace().enumerate().filter(|(i, n)| is(*i, n)).count();
    // (most of them: the user may have given some of them another task)
    if ["n1", "n3", "n4", "n5", "n7"].iter().filter(|n| has(n)).count() < 3 {
        return if has("PrtSc") || has("Pause") { 1 } else { 0 };
    }
    if fits(PLACES_F99) > fits(PLACES_PRO) {
        return 2;
    }
    // (its number pad starts two columns later)
    if [(103, "Num"), (109, "n/"), (84, "PrtSc"), (85, "Insert")].iter().filter(|(p, n)| is(*p, n)).count() >= 2 { 4 } else { 3 }
}
/// `chosen`: by the user, else it is found out.
pub fn of(keymap: &[u8], chosen: Option<usize>) -> Layout {
    let mut l = make(chosen.filter(|m| *m < MODELS.len()).unwrap_or_else(|| guess(keymap)));
    // the places that aren't known: where the key that does this is. (One with another task stays without a place)
    for i in 0..l.keys.len() {
        if l.keys[i].place.is_none() {
            let Some(d) = does(l.keys[i].name) else { continue };
            let taken = |p: usize| l.keys.iter().any(|k| k.place == Some(p));
            l.keys[i].place = keymap.chunks_exact(4).enumerate().find(|(p, k)| *k == d && *p < crate::board::PLANE && !taken(*p)).map(|(p, _)| p);
        }
    }
    l
}
pub fn f99_pro() -> Layout {
    build(MODELS[3], &F99_PRO, Some(PLACES_PRO), 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_whole_and_apart() {
        for (rows, n) in [(&F75, 81), (&F87_PRO, 86), (&F99, 99), (&F99_PRO, 100), (&F108, 104)] {
            let l = build("", rows, None, 4);
            assert_eq!(l.keys.len(), n);
            for (i, a) in l.keys.iter().enumerate() {
                assert!(a.name == "knob" || does(a.name).is_some(), "{}", a.name);
                for b in &l.keys[i + 1..] {
                    let over = |k: usize| a.at[k] + 0.01 < b.at[k] + b.at[k + 2] && b.at[k] + 0.01 < a.at[k] + a.at[k + 2];
                    assert!(!(over(0) && over(1)), "{} {}", a.name, b.name);
                }
            }
        }
    }
    #[test]
    fn places_of_an_f99_pro() {
        let l = f99_pro();
        let of = |n: &str| l.keys.iter().find(|k| k.name == n).unwrap().place;
        assert_eq!((of("Esc"), of("Space"), of("n*"), of("n/")), (Some(0), Some(35), Some(103), Some(97)));
        assert!(l.keys.iter().all(|k| k.name == "knob" || k.place.is_some()));
    }
    /// The table of a keyboard whose keys are at these places, with some more at the end that no key of it has.
    fn table(places: &str) -> Vec<u8> {
        let mut t: Vec<u8> = places.split_whitespace().flat_map(|n| does(n).unwrap_or([0; 4])).collect();
        t.resize(512, 0);
        for (i, n) in ["Pause", "Insert", "PrtSc"].iter().enumerate() {
            t[480 + 4 * i..484 + 4 * i].copy_from_slice(&does(n).unwrap());
        }
        t
    }
    #[test]
    fn an_f99_is_not_an_f108() {
        assert_eq!((guess(&table(PLACES_F99)), guess(&table(PLACES_PRO))), (2, 3));
        assert_eq!(of(&table(PLACES_F99), Some(4)).name, "AULA F108");
    }
}
