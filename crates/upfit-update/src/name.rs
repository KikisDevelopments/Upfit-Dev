//! The name of a version as people read it.

use semver::Version;

/// "0.1.0-beta.2.1" -> "Beta 2.1", "1.0.0" -> "1.0.0". Only for texts: file names, tags, the feed and the comparison keep
/// the number. The betas of a later base name it too ("1.1.0 Beta 1"), or there would be two "Beta 1". Anything else is
/// returned as it is. The same rule is `display()` in tools/release/package.py.
pub fn friendly(version: &str) -> String {
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0')) && !s.is_empty();
    let known = || {
        Version::parse(version).ok()?;
        let (base, beta) = version.split_once("-beta.")?;
        let (n, fix) = beta.split_once('.').map_or((beta, None), |(n, fix)| (n, Some(fix)));
        if !number(n) || n == "0" || !fix.is_none_or(number) {
            return None;
        }
        Some(if base == "0.1.0" { format!("Beta {beta}") } else { format!("{base} Beta {beta}") })
    };
    known().unwrap_or_else(|| version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same table is in tools/release/test_package.py.
    #[test]
    fn versions_have_a_short_name() {
        for (version, name) in [
            ("0.1.0-beta.1", "Beta 1"),
            ("0.1.0-beta.1.1", "Beta 1.1"),
            ("0.1.0-beta.1.2", "Beta 1.2"),
            ("0.1.0-beta.2", "Beta 2"),
            ("0.1.0-beta.2.1", "Beta 2.1"),
            ("0.1.0-beta.3.1", "Beta 3.1"),
            ("0.1.0-beta.10", "Beta 10"),
            ("0.1.0", "0.1.0"),
            ("1.0.0", "1.0.0"),
            ("1.0.1", "1.0.1"),
            ("1.1.0-beta.1", "1.1.0 Beta 1"),
        ] {
            assert_eq!(friendly(version), name, "{version}");
        }
    }

    #[test]
    fn what_it_does_not_understand_stays() {
        for v in ["", "x", "beta.2", "0.1.0-beta", "0.1.0-beta.", "0.1.0-beta.0", "0.1.0-beta.01", "0.1.0-beta.x", "0.1.0-beta.1.x", "0.1.0-beta.1.1.1", "0.1.0-beta2", "0.1.0-rc.1", "0.1.0-hotfix.1", "0.1.0-beta.1+abc", "0.1-beta.1", "2027.01.0"] {
            assert_eq!(friendly(v), v);
        }
    }
}
