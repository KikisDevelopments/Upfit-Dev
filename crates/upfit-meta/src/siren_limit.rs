//! How many siren lights a car may have: one type for every place that asks.
//!
//! Two questions belong together here and must not be mixed up: how many lights a siren setting may
//! drive ([`SirenLimit::rows`]) and whether siren setting ids may be larger than one byte
//! ([`SirenLimit::adjuster`]).

use std::fmt;
use std::ops::RangeInclusive;

/// Project setting (`Scene::props`) that holds the limit as text.
pub const PROP_SIREN_LIMIT: &str = "upfit.siren_limit";

/// The limits this version knows, smallest first: the game alone, and the game with the SirenSetting
/// Limit Adjuster. A new step is added here and nowhere else.
pub const SIREN_LIMITS: &[u32] = &[20, 32];

/// Siren setting ids nobody may use. The readme of the SirenSetting Limit Adjuster v2.0.4 (cp702,
/// github.com/cpast/SirenSetting_Limit_Remover, section "Usage"): "The values 0, 255, and 65535 are
/// reserved, so don't use those specific values."
pub const RESERVED_SIREN_IDS: [u32; 3] = [0, 255, 65535];

/// A known siren limit. The default is the game's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SirenLimit(u32);

impl Default for SirenLimit {
    fn default() -> Self {
        Self::GAME
    }
}

impl fmt::Display for SirenLimit {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Exactly a known limit, for input a person types ([`SirenLimit::from_prop`] is the tolerant one).
impl std::str::FromStr for SirenLimit {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let known = || SIREN_LIMITS.iter().map(u32::to_string).collect::<Vec<_>>().join(" or ");
        SIREN_LIMITS.iter().find(|n| n.to_string() == s.trim()).map(|n| Self(*n)).ok_or_else(|| format!("the siren limit is {}", known()))
    }
}

/// A whole number written the plain way (no sign, no leading zero).
fn number(text: Option<&str>) -> Option<u32> {
    text.map(str::trim).filter(|t| !t.starts_with(['0', '+'])).and_then(|t| t.parse().ok())
}

impl SirenLimit {
    /// The game without an adjuster.
    pub const GAME: Self = Self(SIREN_LIMITS[0]);
    /// The highest limit this version knows.
    pub const LARGEST: Self = Self(SIREN_LIMITS[SIREN_LIMITS.len() - 1]);

    /// The project setting. A number above [`SirenLimit::LARGEST`] comes from a newer Upfit and
    /// counts as the largest one known here ([`newer_note`] says so); everything else that is not a
    /// known limit counts as the game's own. The stored text is never changed by reading it.
    pub fn from_prop(text: Option<&str>) -> Self {
        match number(text) {
            Some(n) if n > Self::LARGEST.0 => Self::LARGEST,
            Some(n) if SIREN_LIMITS.contains(&n) => Self(n),
            _ => Self::GAME,
        }
    }

    /// The smallest known limit with room for siren `n`. `None` = more than any known one.
    pub fn at_least(n: usize) -> Option<Self> {
        SIREN_LIMITS.iter().find(|l| **l as usize >= n).map(|l| Self(*l))
    }

    /// The next larger known limit.
    pub fn next(self) -> Option<Self> {
        SIREN_LIMITS.iter().find(|l| **l > self.0).map(|l| Self(*l))
    }

    /// Lights per siren setting, and the highest `sirenN` bone that lights.
    pub const fn rows(self) -> u32 {
        self.0
    }

    /// Made for a limit adjuster: more lights than the game alone, and ids above one byte.
    pub fn adjuster(self) -> bool {
        self > Self::GAME
    }

    /// The highest siren setting id that is not cut off.
    pub fn max_id(self) -> u32 {
        if self.adjuster() { 65535 } else { 255 }
    }

    /// The ids Upfit picks from by itself. None of them is reserved or used by the game.
    pub fn auto_ids(self) -> RangeInclusive<u32> {
        if self.adjuster() { 1000..=60999 } else { 128..=254 }
    }
}

/// What is wrong with a siren setting id nobody may use ([`RESERVED_SIREN_IDS`]), and which ids to take
/// instead. `None` = the id is not reserved. 0 is left out: in `sirenSettings` it means "no sirens".
///
/// This holds without the adjuster too: a package cannot know which players have it.
pub fn reserved_siren_text(id: u32, limit: SirenLimit) -> Option<String> {
    let free = limit.auto_ids();
    (id != 0 && RESERVED_SIREN_IDS.contains(&id))
        .then(|| format!("siren setting id {id} is reserved by the SirenSetting Limit Adjuster and must not be used: pick one from {} to {}", free.start(), free.end()))
}

/// The setting was made by a newer Upfit for more sirens than this one knows: one line that says so.
pub fn newer_note(text: Option<&str>) -> Option<String> {
    let max = SirenLimit::LARGEST;
    number(text).filter(|n| *n > max.rows()).map(|n| format!("this project was made with a newer Upfit for {n} sirens; this version handles {max}. The setting is kept as it is"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_setting() {
        let rows = |t: &str| SirenLimit::from_prop(Some(t)).rows();
        for (t, want) in [("20", 20), ("32", 32), (" 32 ", 32), ("33", 32), ("40", 32), ("48", 32), ("4000000000", 32)] {
            assert_eq!(rows(t), want, "{t:?}");
        }
        // as before: anything else is the game's own limit
        for t in ["", "abc", "0", "19", "25", "31", "-48", "+48", "032", "048", "48 sirens", "32.0", "99999999999999999999"] {
            assert_eq!(rows(t), 20, "{t:?}");
            assert_eq!(newer_note(Some(t)), None, "{t:?}");
        }
        assert_eq!(SirenLimit::from_prop(None), SirenLimit::GAME);
        assert!(newer_note(None).is_none() && newer_note(Some("20")).is_none() && newer_note(Some("32")).is_none());
        for n in ["40", "48"] {
            assert_eq!(newer_note(Some(n)).unwrap(), format!("this project was made with a newer Upfit for {n} sirens; this version handles 32. The setting is kept as it is"));
        }
    }

    #[test]
    fn typed_by_a_person() {
        assert_eq!("32".parse::<SirenLimit>().unwrap().to_string(), "32");
        for t in ["48", "21", "", "x"] {
            assert_eq!(t.parse::<SirenLimit>().unwrap_err(), "the siren limit is 20 or 32");
        }
    }

    #[test]
    fn steps() {
        assert_eq!([0, 20, 21, 32].map(|n| SirenLimit::at_least(n).unwrap().rows()), [20, 20, 32, 32]);
        assert_eq!(SirenLimit::at_least(33), None);
        assert_eq!(SirenLimit::GAME.next(), Some(SirenLimit::LARGEST));
        assert_eq!(SirenLimit::LARGEST.next(), None);
        assert!(!SirenLimit::GAME.adjuster() && SirenLimit::LARGEST.adjuster());
        assert_eq!((SirenLimit::GAME.max_id(), SirenLimit::LARGEST.max_id()), (255, 65535));
        assert!(SIREN_LIMITS.windows(2).all(|w| w[0] < w[1]));
    }
}
