//! The picture puzzle: tiles that slide into the empty place until the picture is whole again.
use crate::art;
use crate::json::Json;
use crate::panel::{Canvas, Font, Opt};
use crate::store::Widget;
use crate::win;

const SIDE: f32 = 208.0;
/// The picture on the desktop, whatever it is.
pub const DESKTOP: &str = "desktop";
/// The number of the empty place on the board.
fn hole(n: usize) -> u8 {
    (n * n - 1) as u8
}

#[derive(Clone)]
pub struct Game {
    /// Tiles across and down.
    pub n: usize,
    /// At each place, the place where its tile belongs. The last one is the empty one.
    tiles: Vec<u8>,
    pub moves: u32,
    pub seconds: u32,
    /// The clock runs: from the first move until it is solved.
    pub running: bool,
    pub solved: bool,
    /// Only the picture is shown, and the clock waits.
    pub peek: bool,
    /// One of `art::NAMES` or `art::ANIMALS`, `DESKTOP`, "none", or the path of a file.
    pub picture: String,
    pub numbers: bool,
}
impl Game {
    pub fn new() -> Game {
        let mut g = Game { n: 4, tiles: vec![], moves: 0, seconds: 0, running: false, solved: false, peek: false, picture: art::NAMES[0].into(), numbers: false };
        g.shuffle();
        g
    }
    pub fn shuffle(&mut self) {
        let mut rnd = Random::new();
        let n = self.n;
        self.tiles = (0..(n * n) as u8).collect();
        (self.moves, self.seconds, self.running, self.solved, self.peek) = (0, 0, false, false, false);
        // from the whole picture, with moves that are allowed: so it can always be solved
        while self.whole() {
            for _ in 0..n * n * 40 {
                let at = self.empty();
                let across = rnd.below(2) == 0;
                let to = if across { at / n * n + rnd.below(n) } else { rnd.below(n) * n + at % n };
                self.slide(to);
            }
        }
        self.moves = 0;
    }
    fn whole(&self) -> bool {
        self.tiles.iter().enumerate().all(|(i, t)| i == *t as usize)
    }
    fn empty(&self) -> usize {
        self.tiles.iter().position(|t| *t == hole(self.n)).unwrap_or(0)
    }
    /// Move the tile at `from`, and those between it and the empty place, which has to be in its row or column.
    fn slide(&mut self, from: usize) -> bool {
        let (n, at) = (self.n, self.empty());
        let step: isize = if from == at || from >= self.tiles.len() {
            return false;
        } else if from / n == at / n {
            if from > at { 1 } else { -1 }
        } else if from % n == at % n {
            if from > at { n as isize } else { -(n as isize) }
        } else {
            return false;
        };
        let mut i = at;
        while i != from {
            let next = (i as isize + step) as usize;
            self.tiles.swap(i, next);
            i = next;
        }
        true
    }
    pub fn click(&mut self, at: usize) {
        if self.solved || self.peek || !self.slide(at) {
            return;
        }
        self.moves += 1;
        self.solved = self.whole();
        self.running = !self.solved;
    }
    pub fn ticking(&self) -> bool {
        self.running && !self.peek
    }

    pub fn json(&self) -> Json {
        Json::obj(vec![
            ("n", self.n.into()),
            ("tiles", Json::Arr(self.tiles.iter().map(|t| (*t as i64).into()).collect())),
            ("moves", self.moves.into()),
            ("seconds", self.seconds.into()),
            ("running", self.running.into()),
            ("solved", self.solved.into()),
            ("picture", self.picture.as_str().into()),
            ("numbers", self.numbers.into()),
        ])
    }
    /// None if it isn't a board that can be played.
    pub fn read(j: &Json) -> Option<Game> {
        let n = j.num("n")? as usize;
        let tiles: Vec<u8> = j.at("tiles").arr().iter().filter_map(|t| u8::try_from(t.as_i64()?).ok()).collect();
        let mut all = tiles.clone();
        all.sort_unstable();
        if !(3..=5).contains(&n) || !all.iter().copied().eq(0..(n * n) as u8) {
            return None;
        }
        let count = |k: &str| j.num(k).unwrap_or(0.0) as u32;
        Some(Game {
            n,
            tiles,
            moves: count("moves"),
            seconds: count("seconds"),
            running: j.bool("running"),
            solved: j.bool("solved"),
            peek: false,
            picture: j.str("picture").filter(|p| !p.is_empty()).unwrap_or(art::NAMES[0]).to_string(),
            numbers: j.bool("numbers"),
        })
    }
}

/// xorshift: only to mix the tiles.
struct Random(u64);
impl Random {
    fn new() -> Random {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        Random(t ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

/// `folder`: where the painted pictures are.
pub fn draw(w: &Widget, folder: &str) -> Canvas {
    let g = &w.game;
    let mut c = Canvas::new(SIDE + 24.0, SIDE + 56.0).scale(w.size);
    // (the buttons of the widget are at the right)
    let small = |align: &'static str| Font { size: 13.0, weight: 600, align, color: "text" };
    c.text([14.0, 8.0, 70.0, 24.0], &format!("{}:{:02}", g.seconds / 60, g.seconds % 60), small("left"));
    c.text([70.0, 8.0, 100.0, 24.0], &tn!(g.moves as i64, "{0} move", "{0} moves", g.moves), Font { weight: 400, color: "dim", ..small("left") });
    let (l, t) = (12.0, 38.0);
    c.fill([l - 3.0, t - 3.0, SIDE + 6.0, SIDE + 6.0], 6.0, "card");
    let file = match g.picture.as_str() {
        DESKTOP => win::desktop_picture(),
        p if art::ours(p) => art::file(folder, p),
        p => Some(p.to_string()),
    };
    let picture = file.filter(|p| std::path::Path::new(p).is_file()).map(|p| format!("file:{p}"));
    if let Some(p) = picture.as_ref().filter(|_| g.peek || g.solved) {
        c.picture([l, t, SIDE, SIDE], p, [0.0, 0.0, 1.0, 1.0]);
    } else {
        let one = SIDE / g.n as f32;
        for (at, &tile) in g.tiles.iter().enumerate() {
            // (without its picture, the board that is solved shows its numbers)
            if tile == hole(g.n) && !g.solved {
                continue;
            }
            let r = [l + (at % g.n) as f32 * one, t + (at / g.n) as f32 * one, one, one];
            let inner = [r[0] + 0.75, r[1] + 0.75, one - 1.5, one - 1.5];
            match &picture {
                Some(p) => {
                    let k = 1.0 / g.n as f32;
                    c.picture(inner, p, [(tile as usize % g.n) as f32 * k, (tile as usize / g.n) as f32 * k, inner[2] / SIDE, inner[3] / SIDE]);
                }
                None => c.fill(inner, 4.0, "accent"),
            }
            let number = (tile as usize + 1).to_string();
            if picture.is_none() {
                c.text(inner, &number, Font { size: one * 0.4, weight: 600, align: "center", color: "on_accent" });
            } else if g.numbers {
                let wide = if number.len() > 1 { 22.0 } else { 16.0 };
                c.fill([inner[0] + 3.0, inner[1] + 3.0, wide, 16.0], 4.0, "#000000A0");
                c.text([inner[0] + 3.0, inner[1] + 3.0, wide, 16.0], &number, Font { size: 11.0, weight: 600, align: "center", color: "#FFFFFF" });
            }
            c.place(&format!("tile:{at}"), r, false);
        }
    }
    if g.solved {
        c.fill([l + 20.0, t + SIDE - 52.0, SIDE - 40.0, 40.0], 8.0, "#000000B0");
        c.text([l + 24.0, t + SIDE - 52.0, SIDE - 48.0, 40.0], tr!("Solved! Click to play again"), Font { size: 13.0, weight: 600, align: "center", color: "#FFFFFF" });
        c.place("shuffle", [l, t, SIDE, SIDE], false);
    } else if g.peek {
        c.place("peek", [l, t, SIDE, SIDE], false);
    }
    c
}

pub fn menu(w: &Widget) -> Vec<Opt> {
    let g = &w.game;
    let one = |id: &str, name: &str| Opt::new(&format!("picture:{id}"), name).on(id == g.picture);
    let ours = |names: &mut dyn Iterator<Item = &'static str>| names.map(|n| one(n, art::name(n))).collect::<Vec<Opt>>();
    let mut pictures = vec![one(DESKTOP, tr!("The one on the desktop")), Opt::sub(tr!("Animals"), ours(&mut art::ANIMALS.iter().map(|a| a.0))), Opt::sub(tr!("Painted pictures"), ours(&mut art::NAMES.into_iter()))];
    let windows = win::windows_pictures();
    if !windows.is_empty() {
        let named = |(name, files): &(String, Vec<String>)| files.iter().enumerate().map(|(i, f)| one(f, &if files.len() == 1 { name.clone() } else { format!("{name} {}", i + 1) })).collect::<Vec<Opt>>();
        pictures.push(Opt::sub(tr!("From Windows"), windows.iter().flat_map(named).collect()));
    }
    pictures.extend([one("none", tr!("Only numbers")), Opt::line(), Opt::new("pick", tr!("A picture of yours..."))]);
    vec![
        Opt::new("shuffle", tr!("New game")),
        Opt::new("peek", tr!("Show the picture")).on(g.peek),
        Opt::line(),
        Opt::sub(tr!("Picture"), pictures),
        Opt::sub(tr!("Number of tiles"), (3..=5).map(|n| Opt::new(&format!("tiles:{n}"), &format!("{n} \u{00d7} {n}")).on(n == g.n)).collect()),
        Opt::new("numbers", tr!("Numbers on the tiles")).on(g.numbers),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_tiles() {
        let mut g = Game::new();
        g.tiles = (0..16).collect();
        // the empty place is the last one: the whole last row moves
        assert!(g.slide(12) && !g.slide(1) && !g.slide(12));
        assert_eq!(g.tiles[12..], [15, 12, 13, 14]);
        assert!(g.slide(15) && g.whole());
        assert_eq!(Game::read(&g.json()).unwrap().tiles, g.tiles);
    }
}
