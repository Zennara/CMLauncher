use sdl3_sys::time::{SDL_DateTime, SDL_TimeToDateTime};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn label(timestamp: Option<&str>, now: SystemTime) -> String {
    let Some(raw) = timestamp.map(str::trim).filter(|s| !s.is_empty()) else {
        return "never".into();
    };
    let Ok(played) = humantime::parse_rfc3339_weak(raw) else {
        return "unknown".into();
    };
    if let Ok(age) = now.duration_since(played) {
        match age.as_secs() / 60 {
            0 => return "just now".into(),
            1 => return "1 minute ago".into(),
            minutes @ 2..=59 => return format!("{minutes} minutes ago"),
            60..=119 => return "1 hour ago".into(),
            minutes @ 120..=1439 => return format!("{} hours ago", minutes / 60),
            _ => {}
        }
    }
    // Keep UTC on disk. Resolve local time at the instant the game was played.
    let Some(ticks) = played
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
    else {
        return "unknown".into();
    };
    let mut date = SDL_DateTime::default();
    // SAFETY: date is writable for this call. SDL does not retain its address.
    if !unsafe { SDL_TimeToDateTime(ticks, &mut date, true) } {
        return "unknown".into();
    }
    calendar_time(date)
}

fn calendar_time(date: SDL_DateTime) -> String {
    let hour = (date.hour + 11) % 12 + 1;
    let period = if date.hour < 12 { "AM" } else { "PM" };
    format!(
        "{:02}/{:02}/{:04} at {hour}:{:02} {period}",
        date.month, date.day, date.year, date.minute
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn relative_time_uses_complete_units_until_a_full_day() {
        for raw in ["2026-04-25T03:38:06Z", "2026-04-25T03:38:06.1115945Z"] {
            let then = humantime::parse_rfc3339(raw).unwrap();
            for (seconds, shown) in [
                (0, "just now"),
                (59, "just now"),
                (60, "1 minute ago"),
                (300, "5 minutes ago"),
                (3599, "59 minutes ago"),
                (3600, "1 hour ago"),
                (18 * 3600, "18 hours ago"),
                (86_399, "23 hours ago"),
            ] {
                assert_eq!(label(Some(raw), then + Duration::from_secs(seconds)), shown);
            }
            let day = label(Some(raw), then + Duration::from_secs(86_400));
            assert!(
                day.contains("/2026 at ") && (day.ends_with(" AM") || day.ends_with(" PM")),
                "{day}"
            );
            assert_eq!(day, label(Some(raw), then - Duration::from_secs(1)));
        }
        assert_eq!(label(None, UNIX_EPOCH), "never");
        assert_eq!(label(Some("broken"), UNIX_EPOCH), "unknown");
    }

    #[test]
    fn local_calendar_time_handles_midnight_and_noon() {
        for (hour, expected) in [
            (0, "01/09/2026 at 12:05 AM"),
            (12, "01/09/2026 at 12:05 PM"),
            (18, "01/09/2026 at 6:05 PM"),
        ] {
            assert_eq!(
                calendar_time(SDL_DateTime {
                    year: 2026,
                    month: 1,
                    day: 9,
                    hour,
                    minute: 5,
                    ..Default::default()
                }),
                expected
            );
        }
    }
}
