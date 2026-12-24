//! Terse one-unit durations for labels that tick: how long ago something
//! happened (`3s ago`) and how long until something ends (`3s`), plus how long
//! each label holds before its text changes, so a caller can schedule exactly the
//! repaints the label needs.
//!
//! Every label uses one unit — day, hour, minute or second — so it stays short
//! enough for a border. The two sides round in opposite directions: an age rounds
//! **down**, as `git log`-style "3d ago" labels do, so a label never claims more
//! time has passed than has; a countdown rounds **up**, so it never reads `0s`
//! while there is still time left.
//!
//! Pure functions of a [`Duration`]: the caller owns the clock.

use std::time::Duration;

/// The units a label may use, smallest first, as `(seconds, suffix)`.
const UNITS: [(u64, &str); 4] = [(1, "s"), (60, "m"), (3_600, "h"), (86_400, "d")];

/// The age label for something that happened `elapsed` ago: `now` under one
/// second, then `Ns ago`, `Nm ago`, `Nh ago` or `Nd ago`, rounded down.
#[must_use]
pub fn age(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if secs == 0 {
        return "now".to_string();
    }
    let (unit, suffix) = age_unit(secs);
    format!("{}{suffix} ago", secs / unit)
}

/// How long the [`age`] label for `elapsed` holds before its text changes.
///
/// Always positive: the next change is the next whole unit of the label's own
/// scale, so a label in seconds changes every second and one in hours every hour.
#[must_use]
pub fn age_changes_in(elapsed: Duration) -> Duration {
    let (unit, _) = age_unit(elapsed.as_secs());
    let next = (elapsed.as_secs() / unit)
        .saturating_add(1)
        .saturating_mul(unit);
    Duration::from_secs(next).saturating_sub(elapsed)
}

/// The unit an age of `secs` whole seconds reads in.
fn age_unit(secs: u64) -> (u64, &'static str) {
    UNITS
        .iter()
        .rev()
        .copied()
        .find(|(unit, _)| secs >= *unit)
        .unwrap_or(UNITS[0])
}

/// The countdown label for `remaining` time left: `Ns`, `Nm`, `Nh` or `Nd`,
/// rounded up, and never below `1s`.
///
/// A value that rounds up to a whole next unit reads in that unit, so 59.5
/// seconds reads `1m`, never `60s`.
#[must_use]
pub fn remaining(remaining: Duration) -> String {
    let (value, index) = remaining_parts(ceil_secs(remaining));
    format!("{value}{}", UNITS[index].1)
}

/// How long the [`remaining`] label for `remaining` holds before its text
/// changes: the time until the time left falls to the largest value that reads
/// differently. Zero only when `remaining` is zero.
#[must_use]
pub fn remaining_changes_in(remaining: Duration) -> Duration {
    let secs = ceil_secs(remaining);
    let (value, index) = remaining_parts(secs);
    // The label holds while the time left, rounded up, stays above `floor`.
    let floor = match index.checked_sub(1) {
        None => secs.saturating_sub(1),
        Some(below) => {
            let (unit, smaller) = (UNITS[index].0, UNITS[below].0);
            // Above this the smaller unit would already have promoted to this one.
            let promoted = (unit / smaller).saturating_sub(1).saturating_mul(smaller);
            value.saturating_sub(1).saturating_mul(unit).max(promoted)
        },
    };
    remaining.saturating_sub(Duration::from_secs(floor))
}

/// `remaining` in whole seconds, rounded up and at least one.
fn ceil_secs(remaining: Duration) -> u64 {
    let whole = remaining.as_secs();
    let partial = u64::from(remaining.subsec_nanos() > 0);
    whole.saturating_add(partial).max(1)
}

/// A rounded-up count of `secs` seconds as `(value, unit index)`: the largest
/// unit it reaches, each step rounding up, so no value ever equals the next
/// unit's size.
fn remaining_parts(secs: u64) -> (u64, usize) {
    let mut value = secs;
    let mut index = 0;
    while let Some((next, _)) = UNITS.get(index + 1) {
        let ratio = next / UNITS[index].0;
        if value < ratio {
            break;
        }
        value = value.div_ceil(ratio);
        index += 1;
    }
    (value, index)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn age_rounds_down_across_every_unit_boundary() {
        for (elapsed, label) in [
            (Duration::ZERO, "now"),
            (ms(400), "now"),
            (ms(999), "now"),
            (secs(1), "1s ago"),
            (secs(42), "42s ago"),
            (ms(59_999), "59s ago"),
            (secs(60), "1m ago"),
            (secs(90), "1m ago"),
            (secs(59 * 60 + 59), "59m ago"),
            (secs(3_600), "1h ago"),
            (secs(3 * 3_600 + 50 * 60), "3h ago"),
            (secs(23 * 3_600 + 3_599), "23h ago"),
            (secs(86_400), "1d ago"),
            (secs(9 * 86_400), "9d ago"),
        ] {
            assert_eq!(age(elapsed), label, "{elapsed:?}");
        }
    }

    #[test]
    fn remaining_rounds_up_across_every_unit_boundary() {
        for (left, label) in [
            (Duration::ZERO, "1s"),
            (ms(1), "1s"),
            (ms(200), "1s"),
            (secs(1), "1s"),
            (ms(2_300), "3s"),
            (secs(59), "59s"),
            (ms(59_001), "1m"),
            (secs(60), "1m"),
            (secs(61), "2m"),
            (secs(59 * 60), "59m"),
            (secs(59 * 60 + 1), "1h"),
            (secs(3_600), "1h"),
            (secs(3_601), "2h"),
            (secs(23 * 3_600), "23h"),
            (secs(23 * 3_600 + 1), "1d"),
            (secs(25 * 3_600), "2d"),
        ] {
            assert_eq!(remaining(left), label, "{left:?}");
        }
    }

    #[test]
    fn age_changes_at_the_next_whole_unit_of_its_scale() {
        for (elapsed, wait) in [
            (Duration::ZERO, secs(1)),
            (ms(999), ms(1)),
            (secs(1), secs(1)),
            (ms(42_300), ms(700)),
            (secs(59), secs(1)),
            (secs(60), secs(60)),
            (secs(90), secs(30)),
            (secs(59 * 60), secs(60)),
            (secs(3_600), secs(3_600)),
            (secs(3 * 3_600 + 50 * 60), secs(10 * 60)),
            (secs(23 * 3_600), secs(3_600)),
            (secs(86_400), secs(86_400)),
        ] {
            assert_eq!(age_changes_in(elapsed), wait, "{elapsed:?}");
            // Just before the change the label is unchanged; at it, it differs.
            let before = elapsed + wait - Duration::from_nanos(1);
            assert_eq!(age(before), age(elapsed), "{elapsed:?}");
            assert_ne!(age(elapsed + wait), age(elapsed), "{elapsed:?}");
        }
    }

    #[test]
    fn remaining_changes_when_the_time_left_reads_differently() {
        for (left, wait) in [
            (ms(2_300), ms(300)),
            (secs(3), secs(1)),
            (ms(200), ms(200)),
            (secs(60), secs(1)),
            (secs(61), secs(1)),
            (secs(150), secs(30)),
            // `1h` until the time left reads `59m`.
            (secs(59 * 60 + 1), secs(1)),
            (secs(3_600), secs(60)),
            (secs(7_200), secs(3_600)),
            (secs(25 * 3_600), secs(3_600)),
            (secs(86_400), secs(3_600)),
            (secs(2 * 86_400), secs(86_400)),
        ] {
            assert_eq!(remaining_changes_in(left), wait, "{left:?}");
            let at = left - wait;
            let before = at + Duration::from_nanos(1);
            assert_eq!(remaining(before), remaining(left), "{left:?}");
            if !at.is_zero() {
                assert_ne!(remaining(at), remaining(left), "{left:?}");
            }
        }
    }

    #[test]
    fn nothing_left_changes_now() {
        assert_eq!(remaining_changes_in(Duration::ZERO), Duration::ZERO);
    }
}
