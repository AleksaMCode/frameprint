//! Using part of a video: a start and an end, each a time from the start of
//! the video or, written with a minus, before its end. For skipping studio
//! logos before a film or a distributor's card after its credits.

use std::fmt;
use std::str::FromStr;

/// A moment in a video, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePoint {
    /// This long after the start.
    FromStart(u64),
    /// This long before the end (written with a minus, e.g. `-5s`).
    FromEnd(u64),
}

impl TimePoint {
    /// The moment in a video `duration_ms` long, in milliseconds from its
    /// start: 0 at the earliest, `duration_ms` at the latest.
    pub const fn resolve(self, duration_ms: u64) -> u64 {
        match self {
            Self::FromStart(ms) => {
                if ms < duration_ms {
                    ms
                } else {
                    duration_ms
                }
            }
            Self::FromEnd(ms) => duration_ms.saturating_sub(ms),
        }
    }
}

impl FromStr for TimePoint {
    type Err = String;

    /// Parses a time as a clock (`1:23:45`, `83:45`, `0:05.5`), with units
    /// (`1h23m45s`, `90s`, `5m`, `2.5s`) or as plain seconds (`90`, `2.5`),
    /// with a leading minus for a time before the end (`-5s`, `-0:30`).
    /// Seconds take up to three decimals.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("expected a time such as 1:23:45, 90s or -5s, got {text:?}");
        let trimmed = text.trim().to_ascii_lowercase();
        let (from_end, time) = match trimmed.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, trimmed.as_str()),
        };
        let ms = if time.contains(':') {
            clock(time)
        } else if time.ends_with(['h', 'm', 's']) {
            units(time)
        } else {
            seconds(time)
        }
        .ok_or_else(invalid)?;
        Ok(if from_end {
            Self::FromEnd(ms)
        } else {
            Self::FromStart(ms)
        })
    }
}

impl fmt::Display for TimePoint {
    /// As a clock, `h:mm:ss` or `m:ss` with milliseconds when there are any,
    /// and a minus for a time before the end: `1:23:45`, `-0:05.500`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::FromStart(ms) => f.write_str(&clock_text(ms)),
            Self::FromEnd(ms) => write!(f, "-{}", clock_text(ms)),
        }
    }
}

/// `ms` as `h:mm:ss` (or `m:ss` under an hour), with `.mmm` when it is not a
/// whole second.
pub fn clock_text(ms: u64) -> String {
    let total = ms / 1000;
    let (hours, minutes, secs) = (total / 3600, total % 3600 / 60, total % 60);
    let text = if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    };
    if ms.is_multiple_of(1000) {
        text
    } else {
        format!("{text}.{:03}", ms % 1000)
    }
}

/// `[h:]m:ss[.fff]`: with hours, minutes are below 60; seconds always are.
fn clock(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split(':').collect();
    let (hours, minutes, secs) = match parts.as_slice() {
        [minutes, secs] => (0, whole(minutes)?, *secs),
        [hours, minutes, secs] => {
            let minutes = whole(minutes)?;
            (whole(hours)?, (minutes < 60).then_some(minutes)?, *secs)
        }
        _ => return None,
    };
    let secs = seconds(secs).filter(|&ms| ms < 60_000)?;
    hours
        .checked_mul(60)?
        .checked_add(minutes)?
        .checked_mul(60_000)?
        .checked_add(secs)
}

/// Numbers with units in the order `h`, `m`, `s`, each at most once; only
/// seconds may have decimals.
fn units(text: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut rest = text;
    let mut allowed = ['h', 'm', 's'].as_slice();
    while !rest.is_empty() {
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let (number, after) = rest.split_at(end);
        let unit = after.chars().next()?;
        let position = allowed.iter().position(|&u| u == unit)?;
        allowed = allowed.get(position + 1..)?;
        let ms = match unit {
            's' => seconds(number)?,
            'm' => whole(number)?.checked_mul(60_000)?,
            _ => whole(number)?.checked_mul(3_600_000)?,
        };
        total = total.checked_add(ms)?;
        rest = after.get(1..)?;
    }
    Some(total)
}

/// Seconds with up to three decimals, in milliseconds.
fn seconds(text: &str) -> Option<u64> {
    let (secs, fraction) = text.split_once('.').unwrap_or((text, ""));
    if fraction.len() > 3 || (text.contains('.') && fraction.is_empty()) {
        return None;
    }
    let fraction = if fraction.is_empty() {
        0
    } else {
        whole(fraction)? * 10_u64.pow(3 - u32::try_from(fraction.len()).ok()?)
    };
    whole(secs)?.checked_mul(1000)?.checked_add(fraction)
}

/// Digits only, as a number.
fn whole(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Which part of a video to use: from `start` (the beginning if `None`) to
/// `end` (the end if `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Trim {
    /// Where to start.
    pub start: Option<TimePoint>,
    /// Where to stop.
    pub end: Option<TimePoint>,
}

impl Trim {
    /// The part of a video `duration_ms` long to use, as milliseconds from
    /// its start: `start..end`, or `None` when nothing is left (the start is
    /// at or after the end). An end past the video's end is its end.
    pub fn span(self, duration_ms: u64) -> Option<(u64, u64)> {
        let start = self.start.map_or(0, |start| start.resolve(duration_ms));
        let end = self.end.map_or(duration_ms, |end| end.resolve(duration_ms));
        (start < end).then_some((start, end))
    }

    /// True when it uses the whole video, whatever its length.
    pub const fn is_whole(self) -> bool {
        matches!(
            (self.start, self.end),
            (
                None | Some(TimePoint::FromStart(0)),
                None | Some(TimePoint::FromEnd(0))
            )
        )
    }
}

impl fmt::Display for Trim {
    /// E.g. `0:10 to -0:05`, with `start` and `end` for those not given.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.start {
            Some(start) => write!(f, "{start}")?,
            None => f.write_str("start")?,
        }
        f.write_str(" to ")?;
        match self.end {
            Some(end) => write!(f, "{end}"),
            None => f.write_str("end"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<TimePoint, String> {
        text.parse()
    }

    #[test]
    fn times_parse_as_clocks_units_or_seconds() {
        use TimePoint::{FromEnd, FromStart};
        for (text, ms) in [
            ("1:23:45", 5_025_000),
            ("83:45", 5_025_000),
            ("0:05.5", 5500),
            ("2:27:59.25", 8_879_250),
            ("1h23m45s", 5_025_000),
            ("1h", 3_600_000),
            ("5m", 300_000),
            ("90s", 90_000),
            ("2.5s", 2500),
            ("1m0.125s", 60_125),
            ("90", 90_000),
            ("0.001", 1),
            (" 12 ", 12_000),
            ("0", 0),
            ("1H30M", 5_400_000),
        ] {
            assert_eq!(parse(text), Ok(FromStart(ms)), "{text}");
        }
        assert_eq!(parse("-5s"), Ok(FromEnd(5000)));
        assert_eq!(parse("-0:30"), Ok(FromEnd(30_000)));
        assert_eq!(parse("-2"), Ok(FromEnd(2000)));
    }

    #[test]
    fn bad_times_are_refused() {
        for text in [
            "",
            "-",
            "abc",
            "1:2:3:4",
            "1:60:00",
            "1:00:60",
            "0:61",
            "1.5m",
            "5s5m",
            "5m5m",
            "1h-5m",
            "5x",
            "1.",
            ".5",
            "1.2345",
            ":30",
            "1::30",
            "--5s",
            "5 s",
            "s",
            "99999999999999999999",
        ] {
            assert_eq!(
                parse(text),
                Err(format!(
                    "expected a time such as 1:23:45, 90s or -5s, got {text:?}"
                )),
                "{text}"
            );
        }
        // Huge but valid numbers overflow rather than wrap.
        assert!(parse("99999999999999999h").is_err());
        assert!(parse("9999999999999999:00").is_err());
    }

    #[test]
    fn times_print_as_clocks() {
        assert_eq!(TimePoint::FromStart(5_025_000).to_string(), "1:23:45");
        assert_eq!(TimePoint::FromStart(65_000).to_string(), "1:05");
        assert_eq!(TimePoint::FromEnd(5500).to_string(), "-0:05.500");
        assert_eq!(TimePoint::FromStart(0).to_string(), "0:00");
        // They read back as the same time.
        for point in [TimePoint::FromStart(8_879_250), TimePoint::FromEnd(61_001)] {
            assert_eq!(parse(&point.to_string()), Ok(point));
        }
    }

    #[test]
    fn times_resolve_within_the_video() {
        assert_eq!(TimePoint::FromStart(10_000).resolve(60_000), 10_000);
        assert_eq!(TimePoint::FromStart(90_000).resolve(60_000), 60_000);
        assert_eq!(TimePoint::FromEnd(5000).resolve(60_000), 55_000);
        assert_eq!(TimePoint::FromEnd(90_000).resolve(60_000), 0);
    }

    #[test]
    fn a_trim_gives_the_part_left() {
        let trim = |start, end| Trim { start, end };
        let whole = Trim::default();
        assert_eq!(whole.span(60_000), Some((0, 60_000)));
        assert!(whole.is_whole());
        let both = trim(
            Some(TimePoint::FromStart(10_000)),
            Some(TimePoint::FromEnd(5000)),
        );
        assert_eq!(both.span(60_000), Some((10_000, 55_000)));
        assert!(!both.is_whole());
        // An end past the video is its end.
        assert_eq!(
            trim(None, Some(TimePoint::FromStart(90_000))).span(60_000),
            Some((0, 60_000))
        );
        // Nothing left.
        assert_eq!(
            trim(
                Some(TimePoint::FromStart(30_000)),
                Some(TimePoint::FromStart(30_000))
            )
            .span(60_000),
            None
        );
        assert_eq!(
            trim(
                Some(TimePoint::FromEnd(10_000)),
                Some(TimePoint::FromStart(20_000))
            )
            .span(60_000),
            None
        );
        assert_eq!(
            trim(Some(TimePoint::FromStart(60_000)), None).span(60_000),
            None
        );
        // Zero at either end is the whole video.
        assert!(trim(Some(TimePoint::FromStart(0)), Some(TimePoint::FromEnd(0))).is_whole());
        assert!(!trim(None, Some(TimePoint::FromStart(0))).is_whole());
    }

    #[test]
    fn trims_print_both_ends() {
        assert_eq!(Trim::default().to_string(), "start to end");
        let trim = Trim {
            start: Some(TimePoint::FromStart(10_000)),
            end: Some(TimePoint::FromEnd(5000)),
        };
        assert_eq!(trim.to_string(), "0:10 to -0:05");
        assert_eq!(clock_text(3_600_001), "1:00:00.001");
    }
}
