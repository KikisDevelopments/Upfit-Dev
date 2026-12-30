//! The release version as the four numbers Windows wants. `tools/release/package.py` (`numeric`) does the same for the
//! installer and must agree: both have a test with the same table.

/// Four 16 bit numbers in one: the three of the version, then one for the label:
///
/// | Label | Fourth number | |
/// |---|---|---|
/// | `beta.N` | N * 10 | N 1 to 99 |
/// | `beta.N.M` | N * 10 + M | M 0 to 9 |
/// | none | 1000 | the full release is the highest |
///
/// Not simply the last number of the label: 0.1.0-beta.1 was shipped as 0.1.0.1, and 0.1.0-beta.1.1 would get the same.
/// Now every later version is above it.
pub fn numeric(release: &str) -> Result<u64, String> {
    let bad = |why: &str| format!("version {release}: {why}. Allowed: 1.2.3, 1.2.3-beta.N and 1.2.3-beta.N.M with N 1 to 99 and M 0 to 9");
    // digits only and no zero in front, as in a semantic version
    let number = |s: &str, max: u64| Some(s).filter(|s| s.bytes().all(|b| b.is_ascii_digit()) && (*s == "0" || !s.starts_with('0'))).and_then(|s| s.parse::<u64>().ok()).filter(|n| *n <= max);
    let (core, label) = release.split_once('-').map_or((release, None), |(core, label)| (core, Some(label)));
    let core: Option<Vec<u64>> = core.split('.').map(|s| number(s, 0xffff)).collect();
    let core = core.filter(|c| c.len() == 3).ok_or_else(|| bad("the part before the label is not three numbers up to 65535"))?;
    let last = match label {
        None => 1000,
        Some(label) => {
            let parts: Vec<&str> = label.split('.').collect();
            let (name, n, m) = match parts[..] {
                [name, n] => (name, n, "0"),
                [name, n, m] => (name, n, m),
                _ => return Err(bad("the label is not a name with one or two numbers")),
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase()) {
                return Err(bad("the label does not start with a name in small letters"));
            }
            let n = number(n, 99).filter(|n| *n > 0).ok_or_else(|| bad("the first number of the label is not 1 to 99"))?;
            n * 10 + number(m, 9).ok_or_else(|| bad("the second number of the label is not 0 to 9"))?
        }
    };
    Ok(core.iter().fold(0, |v, n| (v << 16) | n) << 16 | last)
}

#[cfg(test)]
mod tests {
    use super::numeric;

    /// The same table is in `tools/release/test_package.py`.
    const TABLE: [(&str, [u64; 4]); 11] = [
        ("0.1.0-beta.1", [0, 1, 0, 10]),
        ("0.1.0-beta.1.1", [0, 1, 0, 11]),
        ("0.1.0-beta.1.9", [0, 1, 0, 19]),
        ("0.1.0-beta.2", [0, 1, 0, 20]),
        ("0.1.0-beta.3", [0, 1, 0, 30]),
        ("0.1.0-beta.3.1", [0, 1, 0, 31]),
        ("0.1.0-beta.10.3", [0, 1, 0, 103]),
        ("0.1.0-rc.99.9", [0, 1, 0, 999]),
        ("0.1.0", [0, 1, 0, 1000]),
        ("0.1.1-beta.1", [0, 1, 1, 10]),
        ("1.20.300", [1, 20, 300, 1000]),
    ];
    const BAD: [&str; 18] = [
        "", "0.1", "0.1.0.1", "0.1.x", "0.1.65536", "0.01.0", "0.1.0-", "0.1.0-beta", "0.1.0-beta.0", "0.1.0-beta.100", "0.1.0-beta.x", "0.1.0-beta.01", "0.1.0-beta.1.10",
        "0.1.0-beta.1.x", "0.1.0-beta.1.", "0.1.0-beta.1.1.1", "0.1.0-1.1", "0.1.0-beta.+1",
    ];

    #[test]
    fn the_file_version_of_a_release() {
        let shipped = 1u64 << 32 | 1; // 0.1.0.1
        let mut before = shipped;
        for (release, [a, b, c, d]) in TABLE {
            let n = numeric(release).unwrap();
            assert_eq!(n, a << 48 | b << 32 | c << 16 | d, "{release}");
            assert!(n > before, "{release} is not above the one before it");
            before = n;
        }
    }

    #[test]
    fn a_version_of_another_shape_is_an_error() {
        for release in BAD {
            let e = numeric(release).unwrap_err();
            assert!(e.contains("Allowed: ") && e.contains(release), "{release}: {e}");
        }
    }
}
