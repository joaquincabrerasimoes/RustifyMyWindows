//! What each display shows (a part of the desktop, the picture of another one, nothing) and
//! dynamic refresh rate, as display configurations.
use super::*;

pub(super) type Target = (Luid, u32);
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Show {
    Extend,
    /// The same picture as this one.
    Copy(Target),
    Nothing,
}
/// The groups of displays with the same picture after `t` shows something else. None when nothing
/// would be left on.
pub(super) fn regroup(groups: &[Vec<Target>], t: Target, show: Show) -> Option<Vec<Vec<Target>>> {
    let mut v: Vec<Vec<Target>> = groups.iter().map(|g| g.iter().copied().filter(|&x| x != t).collect()).collect();
    match show {
        Show::Extend => v.push(vec![t]),
        Show::Copy(of) => v.iter_mut().find(|g| g.contains(&of))?.push(t),
        Show::Nothing => {}
    }
    v.retain(|g| !g.is_empty());
    (!v.is_empty()).then_some(v)
}

const VIRTUAL_MODES: u32 = 0x8000; // SDC_VIRTUAL_MODE_AWARE
const PATH_VIRTUAL: u32 = 8;
impl Config {
    fn virt(&self) -> bool {
        self.aware & VIRTUAL_MODES != 0
    }
    /// Index of the source mode of a path, in `modes`.
    fn source_mode(&self, p: &PathInfo) -> Option<usize> {
        let i = if self.virt() { p.src_mode >> 16 } else { p.src_mode } as usize;
        self.modes.get(i).filter(|m| m.kind == 1).map(|_| i)
    }
    /// Where the desktop of a path is.
    pub(super) fn origin(&self, p: &PathInfo) -> Option<(i32, i32)> {
        self.source_mode(p).map(|i| (self.modes[i].u[3] as i32, self.modes[i].u[4] as i32))
    }
    fn test(&self) -> bool {
        let flags = 0x40 /*SDC_VALIDATE*/ | SDC_SUPPLIED | SDC_ALLOW_CHANGES | self.aware;
        unsafe { SetDisplayConfig(self.paths.len() as u32, self.paths.as_ptr(), self.modes.len() as u32, self.modes.as_ptr(), flags) == 0 }
    }
}
/// The configuration for these groups. `all`: every possible path. `keep`: groups that don't
/// change keep their modes and place, else Windows chooses all of them. `own`: each display of a
/// group has its own source, tied by a clone group (what adapters with virtual modes want), else
/// they share one.
pub(super) fn build(all: &[PathInfo], now: &Config, groups: &[Vec<Target>], keep: bool, own: bool) -> Option<Config> {
    let virt = now.virt();
    if own && !virt {
        return None;
    }
    let active = |t: &Target| now.paths.iter().find(|p| p.flags & PATH_ACTIVE != 0 && (p.dst, p.dst_id) == *t);
    let same = |a: &PathInfo, b: &PathInfo| (a.src, a.src_id) == (b.src, b.src_id) || now.origin(a).is_some_and(|o| now.origin(b) == Some(o));
    // a group is kept when its displays show the same picture now, and no other does
    let kept = |g: &Vec<Target>| {
        let Some(first) = g.first().and_then(active) else { return false };
        let with: Vec<Target> = now.paths.iter().filter(|p| p.flags & PATH_ACTIVE != 0 && same(p, first)).map(|p| (p.dst, p.dst_id)).collect();
        keep && now.origin(first).is_some() && with.len() == g.len() && with.iter().all(|t| g.contains(t))
    };
    let mut c = Config { paths: vec![], modes: vec![], aware: now.aware };
    let mut used: Vec<(Luid, u32)> = vec![];
    let mut moved: Vec<(u32, u32)> = vec![];
    let mut carry = |i: u32, out: &mut Vec<ModeInfo>| {
        let Some(m) = now.modes.get(i as usize) else { return u32::MAX };
        if let Some(n) = moved.iter().find(|n| n.0 == i) {
            return n.1;
        }
        out.push(*m);
        moved.push((i, out.len() as u32 - 1));
        out.len() as u32 - 1
    };
    for p in groups.iter().filter(|g| kept(g)).flatten().filter_map(active) {
        let mut p = *p;
        if virt {
            p.src_mode = p.src_mode & 0xFFFF | carry(p.src_mode >> 16, &mut c.modes) << 16;
            p.dst_mode = carry(p.dst_mode & 0xFFFF, &mut c.modes) & 0xFFFF | carry(p.dst_mode >> 16, &mut c.modes) << 16;
        } else {
            p.src_mode = carry(p.src_mode, &mut c.modes);
            p.dst_mode = carry(p.dst_mode, &mut c.modes);
        }
        used.push((p.src, p.src_id));
        c.paths.push(p);
    }
    // the desktop needs a display at its origin
    if keep && !c.paths.iter().any(|p| c.origin(p) == Some((0, 0))) {
        return None;
    }
    for (n, g) in groups.iter().enumerate().filter(|(_, g)| !kept(g)) {
        let mut mine: Vec<(Luid, u32)> = vec![];
        for t in g {
            let of = |p: &&PathInfo| (p.dst, p.dst_id) == *t && p.available != 0;
            let shared = all.iter().filter(of).find(|p| !own && mine.contains(&(p.src, p.src_id)));
            // sources of one adapter only: without clone groups the others can't show this picture
            if shared.is_none() && !own && !mine.is_empty() && (!virt || mine.iter().any(|m| m.0 == t.0)) {
                return None;
            }
            let p = shared.or_else(|| all.iter().filter(of).find(|p| !used.contains(&(p.src, p.src_id))))?;
            used.push((p.src, p.src_id));
            mine.push((p.src, p.src_id));
            let (rotation, scaling) = active(t).map_or((1, 128 /*preferred*/), |o| (o.rotation, o.scaling));
            c.paths.push(PathInfo {
                src_mode: if virt { 0xFFFF_0000 | n as u32 } else { NO_MODE },
                dst_mode: NO_MODE,
                rotation,
                scaling,
                rate: [0, 0],
                scan: 0,
                flags: PATH_ACTIVE | if virt { PATH_VIRTUAL } else { 0 },
                ..*p
            });
        }
    }
    Some(c)
}
pub(super) fn apply(groups: &[Vec<Target>]) -> Result<(), String> {
    let now = Config::now().ok_or(tr!("The displays couldn't be read."))?;
    let flags = 1 /*QDC_ALL_PATHS*/ | if now.virt() { 0x10 } else { 0 } | if now.aware & 0x2_0000 != 0 { 0x40 } else { 0 };
    let (all, _) = query(flags).ok_or(tr!("The displays couldn't be read."))?;
    let ways = [(true, true), (true, false), (false, true), (false, false)];
    let mut r = Err(tr!("Your graphics hardware can't show this combination.").to_string());
    for c in ways.iter().filter_map(|&(keep, own)| build(&all, &now, groups, keep, own)).filter(Config::test) {
        r = c.apply(false);
        if r.is_ok() {
            break;
        }
    }
    r
}

// ------------------------------------------------------------------ dynamic refresh rate
const PATH_BOOST: u32 = 0x10; // DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE
pub(super) fn boosted(p: &PathInfo) -> bool {
    p.flags & PATH_BOOST != 0
}
/// The everyday rate of a display that runs at `num/den` and goes up to it when it helps: about
/// 60 Hz, when the display goes that low. Windows' own rule.
pub(super) fn calm_rate(num: u32, den: u32, lowest: f64) -> Option<[u32; 2]> {
    if den == 0 {
        return None;
    }
    let hz = num as f64 / den as f64;
    if (hz * 0.5).round() < 60.0 {
        return None;
    }
    let n = (hz / 60.0) as u32;
    let part = |d: u32| Some([num, den.checked_mul(d)?]);
    let fits = |d: u32| (hz / d as f64).round() == 60.0 && hz / d as f64 >= lowest;
    if n > 1 && hz == n as f64 * 60.0 && lowest <= 60.0 {
        Some([60, 1])
    } else if fits(n + 1) {
        part(n + 1)
    } else if n > 1 && fits(n) {
        part(n)
    } else {
        (n > 1 && lowest <= 60.0).then_some([60, 1])
    }
}
/// Turn dynamic refresh rate on or off for a display, in a configuration.
pub(super) fn boost(c: &mut Config, t: Target, on: bool, lowest: f64) -> Option<()> {
    if c.aware & 0x2_0000 == 0 {
        return None;
    }
    let p = c.paths.iter_mut().find(|p| p.flags & PATH_ACTIVE != 0 && (p.dst, p.dst_id) == t)?;
    let m = c.modes.get_mut((p.dst_mode >> 16) as usize).filter(|m| m.kind == 2)?;
    let real = [m.u[4], m.u[5]];
    if on {
        if p.scan > 1 {
            return None; // interlaced
        }
        p.rate = calm_rate(real[0], real[1], lowest)?;
        p.flags |= PATH_BOOST;
    } else {
        p.rate = real;
        p.flags &= !PATH_BOOST;
    }
    // Windows works out the picture on the screen and the size of the signal again
    p.dst_mode |= 0xFFFF;
    (m.u[6], m.u[7], m.u[11]) = (0, 0, p.scan);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Luid = Luid { lo: 7, hi: 0 };
    fn path(src_id: u32, dst_id: u32) -> PathInfo {
        PathInfo { src: A, src_id, dst: A, dst_id, available: 1, src_mode: NO_MODE, dst_mode: NO_MODE, rotation: 1, scaling: 1, ..Default::default() }
    }
    /// Three displays side by side, 3 sources.
    fn three() -> (Vec<PathInfo>, Config) {
        let all = (0..3).flat_map(|s| (10..13).map(move |t| path(s, t))).collect();
        let mut c = Config { paths: vec![], modes: vec![], aware: 0x2_8000 };
        for i in 0..3 {
            let n = c.modes.len() as u32;
            let mut s = ModeInfo { kind: 1, id: i, adapter: A, ..Default::default() };
            s.u[3] = i * 1920;
            c.modes.extend([s, ModeInfo { kind: 2, id: 10 + i, adapter: A, ..Default::default() }]);
            c.paths.push(PathInfo { src_mode: n << 16 | 0xFFFF, dst_mode: (n + 1) << 16 | 0xFFFF, flags: PATH_ACTIVE | PATH_VIRTUAL, ..path(i, 10 + i) });
        }
        (all, c)
    }

    #[test]
    fn regrouping() {
        let g = vec![vec![(A, 10)], vec![(A, 11)], vec![(A, 12)]];
        let v = regroup(&g, (A, 12), Show::Copy((A, 11))).unwrap();
        assert!(v == [vec![(A, 10)], vec![(A, 11), (A, 12)]]);
        assert!(regroup(&v, (A, 12), Show::Extend).unwrap() == g);
        assert!(regroup(&g, (A, 10), Show::Nothing).unwrap() == g[1..]);
        assert!(regroup(&g[..1], (A, 10), Show::Nothing).is_none());
    }

    #[test]
    fn duplicating_two_of_three_keeps_the_first() {
        let (all, now) = three();
        let g = vec![vec![(A, 10)], vec![(A, 11), (A, 12)]];
        let c = build(&all, &now, &g, true, true).unwrap();
        assert_eq!((c.paths.len(), c.modes.len()), (3, 2));
        assert_eq!((c.paths[0].src_mode, c.paths[0].dst_mode), (0xFFFF, 1 << 16 | 0xFFFF));
        // one clone group, no modes, a source each
        assert_eq!([c.paths[1].src_mode, c.paths[2].src_mode], [0xFFFF_0001; 2]);
        assert_eq!([c.paths[1].src_id, c.paths[2].src_id], [1, 2]);
        // or one source for both
        let c = build(&all, &now, &g, true, false).unwrap();
        assert_eq!([c.paths[1].src_id, c.paths[2].src_id], [1, 1]);
    }

    #[test]
    fn disconnecting() {
        let (all, now) = three();
        let c = build(&all, &now, &[vec![(A, 10)], vec![(A, 12)]], true, true).unwrap();
        assert_eq!((c.paths.len(), c.modes.len()), (2, 4));
        assert_eq!(c.origin(&c.paths[1]), Some((3840, 0)));
        // without the main display, Windows arranges the others again
        let rest = [vec![(A, 11)], vec![(A, 12)]];
        assert!(build(&all, &now, &rest, true, true).is_none());
        assert!(build(&all, &now, &rest, false, true).unwrap().modes.is_empty());
    }

    #[test]
    fn dynamic_rates() {
        assert_eq!(calm_rate(120, 1, 48.0), Some([60, 1]));
        assert_eq!(calm_rate(120_000, 1001, 48.0), Some([120_000, 2002]));
        assert_eq!(calm_rate(144, 1, 48.0), Some([60, 1]));
        assert_eq!(calm_rate(240, 1, 48.0), Some([60, 1]));
        assert_eq!(calm_rate(90, 1, 48.0), None);
        assert_eq!(calm_rate(120, 1, 120.0), None);
        assert_eq!(calm_rate(60, 0, 48.0), None);
    }

    #[test]
    fn boosting_and_back() {
        let (_, mut c) = three();
        c.modes[1].u[4..6].copy_from_slice(&[120, 1]);
        c.paths[0].rate = [120, 1];
        assert!(boost(&mut c, (A, 10), true, 48.0).is_some());
        assert_eq!((c.paths[0].rate, boosted(&c.paths[0]), c.paths[0].dst_mode), ([60, 1], true, 1 << 16 | 0xFFFF));
        assert!(boost(&mut c, (A, 10), false, 48.0).is_some());
        assert_eq!((c.paths[0].rate, boosted(&c.paths[0])), ([120, 1], false));
    }
}
