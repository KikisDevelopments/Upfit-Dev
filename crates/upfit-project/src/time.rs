//! Minimal UTC timestamp formatting (no chrono dependency).

use std::time::{SystemTime, UNIX_EPOCH};

/// (year, month, day) from days since 1970-01-01 (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub struct Utc {
    pub y: i64,
    pub mo: u32,
    pub d: u32,
    pub h: u32,
    pub mi: u32,
    pub s: u32,
    pub ms: u32,
}

pub fn utc(t: SystemTime) -> Utc {
    let dur = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    let sod = secs.rem_euclid(86_400) as u32;
    Utc { y, mo, d, h: sod / 3600, mi: sod / 60 % 60, s: sod % 60, ms: dur.subsec_millis() }
}

/// `2026-12-16T22:45:01.123Z`
pub fn rfc3339(t: SystemTime) -> String {
    let u = utc(t);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", u.y, u.mo, u.d, u.h, u.mi, u.s, u.ms)
}

pub fn now_rfc3339() -> String {
    rfc3339(SystemTime::now())
}

/// File-name-safe, lexicographically sortable: `20261216T224501.123Z`
pub fn stamp(t: SystemTime) -> String {
    let u = utc(t);
    format!("{:04}{:02}{:02}T{:02}{:02}{:02}.{:03}Z", u.y, u.mo, u.d, u.h, u.mi, u.s, u.ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn known_dates() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        // 2026-12-16T22:45:01.123Z
        let t = UNIX_EPOCH + Duration::from_millis(1_797_461_101_123);
        assert_eq!(rfc3339(t), "2026-12-16T22:45:01.123Z");
        assert_eq!(stamp(t), "20261216T224501.123Z");
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400); // 2000-02-29
        assert_eq!(&rfc3339(leap)[..10], "2000-02-29");
    }
}
