//! Comparing versions. The online installer (`online/`) includes this file too.

use std::cmp::Ordering;

/// Semver precedence: 0.1.0-alpha < 0.1.0-alpha.2 < 0.1.0-beta < 0.1.0. Build metadata (+...)
/// is ignored; unparsable parts count as 0.
pub fn compare(a: &str, b: &str) -> Ordering {
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('+').next().unwrap_or("");
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (v, None),
        };
        let nums: Vec<u64> = core.split('.').map(|n| n.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(3).collect();
        (nums, pre.map(|p| p.split('.').map(str::to_string).collect::<Vec<_>>()))
    };
    let (an, ap) = split(a);
    let (bn, bp) = split(b);
    an.cmp(&bn).then_with(|| match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => {
            for (p, q) in x.iter().zip(y.iter()) {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => p.cmp(q),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            x.len().cmp(&y.len())
        }
    })
}

/// "alpha", "beta", "rc" (for a label next to a version), or "".
pub fn stage(version: &str) -> &str {
    version.split_once('-').map(|(_, p)| p.split('.').next().unwrap_or(p)).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_order() {
        let v = ["0.1.0-alpha", "0.1.0-alpha.2", "0.1.0-alpha.10", "0.1.0-beta", "0.1.0-rc.1", "0.1.0", "0.1.1", "0.5.0-beta", "0.10.0"];
        for w in v.windows(2) {
            assert_eq!(compare(w[0], w[1]), Ordering::Less, "{} < {}", w[0], w[1]);
            assert_eq!(compare(w[1], w[0]), Ordering::Greater);
        }
        assert_eq!(compare("v1.2.3", "1.2.3+build5"), Ordering::Equal);
        assert_eq!(stage("0.5.0-beta"), "beta");
        assert_eq!(stage("0.1.0-alpha.3"), "alpha");
        assert_eq!(stage("1.0.0"), "");
    }
}
