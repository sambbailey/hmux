//! UTC ISO-8601 timestamps as milliseconds since the Unix epoch, without a
//! date crate: transcript records carry `2026-11-30T14:52:08.685Z`.

fn leap(y: u64) -> bool {
    (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400)
}

fn days_in_month(y: u64, m: u64) -> u64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap(y) => 29,
        _ => 28,
    }
}

/// Days from 1970-01-01 to the civil date (valid for years from 1970).
fn days_from_civil(y: u64, m: u64, d: u64) -> u64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]Z` (UTC, from 1970) as epoch milliseconds;
/// anything else, including an offset like `+01:00`, is `None`.
pub fn parse_iso_ms(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() < 20 || b[b.len() - 1] != b'Z' {
        return None;
    }
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<u64> {
        let t = &s[a..z];
        if t.is_empty() || !t.bytes().all(|c| c.is_ascii_digit()) {
            None
        } else {
            t.parse().ok()
        }
    };
    let (y, mo, d, h, mi, sec) = (
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    if y < 1970
        || !(1..=12).contains(&mo)
        || d < 1
        || d > days_in_month(y, mo)
        || h > 23
        || mi > 59
        || sec > 59
    {
        return None;
    }
    let frac = &s[19..s.len() - 1];
    let ms = if frac.is_empty() {
        0
    } else {
        let digits = frac.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        format!("{:0<3}", &digits[..digits.len().min(3)])
            .parse()
            .ok()?
    };
    Some((((days_from_civil(y, mo, d) * 24 + h) * 60 + mi) * 60 + sec) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utc_timestamps_with_and_without_a_fraction() {
        assert_eq!(
            parse_iso_ms("2026-11-30T14:52:08.685Z"),
            Some(1796050328685)
        );
        assert_eq!(parse_iso_ms("2026-11-30T14:52:08Z"), Some(1796050328000));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(parse_iso_ms("2026-11-30T14:52:08.6Z"), Some(1796050328600));
    }

    #[test]
    fn handles_leap_days() {
        assert_eq!(parse_iso_ms("2024-02-29T00:00:00Z"), Some(1709164800000));
        assert_eq!(
            parse_iso_ms("2024-03-01T00:00:00Z"),
            Some(1709164800000 + 86_400_000)
        );
    }

    #[test]
    fn anything_else_is_none() {
        for s in [
            "garbage",
            "",
            "2026-11-30T14:52:08+01:00",
            "2026-11-30 14:52:08Z",
            "2026-13-01T00:00:00Z",
            "2026-11-31T00:00:00Z",
            "2026-11-30T24:00:00Z",
            "2026-11-30T14:52:08.Z",
            "1969-12-31T23:59:59Z",
        ] {
            assert_eq!(parse_iso_ms(s), None, "{s:?}");
        }
    }
}
