//! `major.minor.patch[-pre]` versions with semver ordering (no build metadata semantics).

use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release tag (`beta.1`); a pre-release sorts before the plain version.
    pub pre: String,
}

impl Version {
    /// Parse `1`, `1.2`, `1.2.3`, `1.2.3-beta.1`, `1.2.3-beta.1.1` (missing parts = 0; `+build` ignored).
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches('v');
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, p.to_string()),
            Some(_) => return None,
            None => (s, String::new()),
        };
        let mut it = core.split('.');
        let mut n = [0u64; 3];
        for (i, slot) in n.iter_mut().enumerate() {
            match it.next() {
                Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => *slot = p.parse().ok()?,
                Some(_) => return None,
                None if i > 0 => break,
                None => return None,
            }
        }
        if it.next().is_some() {
            return None;
        }
        Some(Version { major: n[0], minor: n[1], patch: n[2], pre })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre)?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(o.major, o.minor, o.patch)).then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => cmp_pre(&self.pre, &o.pre),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

fn cmp_pre(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.split('.'), b.split('.'));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    _ => p.cmp(q),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Version;

    #[test]
    fn ordering() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("1.0.0") > v("1.0.0-beta.2"));
        assert!(v("1.0.0-beta.10") > v("1.0.0-beta.2"));
        assert!(v("1.10") > v("1.9.9"));
        assert_eq!(v("2"), v("2.0.0"));
        assert_eq!(v("1.2.3-rc.1").to_string(), "1.2.3-rc.1");
        // a fix of a beta is after that beta and before the next one
        let order = ["1.2.3-beta.1", "1.2.3-beta.1.1", "1.2.3-beta.1.2", "1.2.3-beta.1.10", "1.2.3-beta.2", "1.2.3-beta.10", "1.2.3"].map(v);
        assert!(order.is_sorted_by(|a, b| a < b), "{order:?}");
        assert_eq!((order[1].pre.as_str(), order[1].to_string().as_str()), ("beta.1.1", "1.2.3-beta.1.1"));
        for bad in ["", "x", "1..2", "1.2.3.4", "1.-2", "1.2-"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }
}
