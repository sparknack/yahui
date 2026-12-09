//! The recording's clock: timestamps written into records the recording
//! leaves without one (milliseconds since the epoch, UTC).

/// `YYYY-MM-DDTHH:MM:SS[.fff]Z` → milliseconds since the epoch.
pub fn parse(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let mut ms = 0;
    if let Some(f) = s[19..].strip_prefix('.') {
        let digits: String = f.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            ms = format!("{:0<3}", &digits[..digits.len().min(3)]).parse().ok()?;
        }
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + hh * 3600 + mm * 60 + ss) * 1000 + ms)
}

/// Milliseconds since the epoch → `(y, m, d, hh, mm, ss, ms)`.
fn civil(ms: i64) -> (i64, i64, i64, i64, i64, i64, i64) {
    let secs = ms.div_euclid(1000);
    let frac = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60, frac)
}

/// A timestamp in one of the formats agents write:
/// `iso_ms` (`2026-11-20T09:00:00.000Z`), `iso` (`2026-11-20T09:00:00Z`),
/// `epoch_ms` and `epoch_s` (numbers).
pub fn format(ms: i64, fmt: &str) -> serde_json::Value {
    let (y, mo, d, h, mi, s, f) = civil(ms);
    match fmt {
        "iso" => format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z").into(),
        "epoch_ms" => ms.into(),
        "epoch_s" => ms.div_euclid(1000).into(),
        _ => format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{f:03}Z").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let ms = parse("2026-11-20T09:00:01.250Z").unwrap();
        assert_eq!(format(ms, "iso_ms"), "2026-11-20T09:00:01.250Z");
        assert_eq!(format(ms, "iso"), "2026-11-20T09:00:01Z");
        assert_eq!(parse("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(format(1_700_000_000_000, "iso"), "2023-11-14T22:13:20Z");
        assert_eq!(format(ms, "epoch_s"), serde_json::json!(ms / 1000));
    }
}
