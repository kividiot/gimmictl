//! Actuation point and rapid trigger. Layout derived from inglorious-core-linux
//! (MIT, see licenses/inglorious-core-linux.txt).
use crate::protocol::{command, Report};
use std::fmt;

/// Tenths of a millimetre of key travel. The keyboard stores one less than this and at least 1,
/// so 0.1 and 0.2 mm would be the same to it; 0.2 is the lowest that means what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Travel(u8);

/// Travel below this point is ignored, so it is also the highest usable value. This is what the
/// official app sends unless told otherwise.
const DEADZONE: Travel = Travel(37);
pub const MIN: Travel = Travel(2);
pub const MAX: Travel = DEADZONE;

impl Travel {
    /// What the official app starts from.
    pub const DEFAULT: Self = Self(20);

    /// The nearest distance within the limits.
    pub fn from_tenths(tenths: u8) -> Self {
        Self(tenths).clamp(MIN, MAX)
    }

    /// One tenth more or less, within the limits.
    pub fn step(self, up: bool) -> Self {
        let next = if up { self.0 + 1 } else { self.0 - 1 };
        Self(next).clamp(MIN, MAX)
    }

    pub fn tenths(self) -> u8 {
        self.0
    }

    /// Millimetres without the unit, as `parse_travel` reads them.
    pub fn number(self) -> String {
        format!("{}.{}", self.0 / 10, self.0 % 10)
    }

    fn byte(self) -> u8 {
        self.0 - 1
    }
}

impl Default for RapidTrigger {
    /// What the official app starts from.
    fn default() -> Self {
        Self {
            press: Travel(2),
            release: Travel(3),
        }
    }
}

impl fmt::Display for Travel {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} mm", self.number())
    }
}

/// Reads millimetres with at most one decimal, such as `1.5`.
pub fn parse_travel(s: &str) -> Result<Travel, String> {
    let error = || format!("expected {MIN} to {MAX}, in steps of 0.1");
    let (whole, tenths) = s.split_once('.').unwrap_or((s, "0"));
    let digit = |s: &str| match s.as_bytes() {
        [d @ b'0'..=b'9'] => Some(d - b'0'),
        _ => None,
    };
    let travel = digit(whole)
        .zip(digit(tenths))
        .map(|(whole, tenths)| Travel(whole * 10 + tenths))
        .ok_or_else(error)?;
    if (MIN..=MAX).contains(&travel) {
        Ok(travel)
    } else {
        Err(error())
    }
}

/// How far a key must move back down to press again, and up to release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RapidTrigger {
    pub press: Travel,
    pub release: Travel,
}

/// Where keys register, and rapid trigger if it is on.
pub type Actuation = (Travel, Option<RapidTrigger>);

/// Reads one distance for both directions, or `press,release`.
pub fn parse_rapid_trigger(s: &str) -> Result<RapidTrigger, String> {
    let (press, release) = s.split_once(',').unwrap_or((s, s));
    Ok(RapidTrigger {
        press: parse_travel(press)?,
        release: parse_travel(release)?,
    })
}

/// Makes the active profile use its own actuation instead of one of the presets built into the
/// keyboard. Has to come before `set_all_keys`.
pub fn use_custom() -> Report {
    command(&[0x1d, 3])
}

/// Asks whether the active profile uses its own actuation or a preset.
pub fn get_mode() -> Report {
    command(&[0x9d])
}

/// Whether a preset is in use, so that custom actuation has no effect. False if not reported.
pub fn uses_preset(reply: &Report) -> bool {
    reply[..8] != get_mode()[..8] && reply[1] != 3
}

pub fn parse_mode(reply: &Report) -> String {
    if reply[..8] == get_mode()[..8] {
        return "not reported by this firmware".into();
    }
    match reply[1] {
        3 => "custom".into(),
        n => format!("built-in preset ({n})"),
    }
}

/// Sets every key in one layer of one profile. Both are 0-based.
pub fn set_all_keys(
    (profile, layer): (u8, u8),
    point: Travel,
    rapid: Option<RapidTrigger>,
) -> Result<Report, String> {
    if profile > 2 || layer > 2 {
        return Err(format!("invalid profile {profile} or layer {layer}"));
    }
    let flags = if rapid.is_some() { 0x80 } else { 0 };
    let all_keys = 1;
    let mut r = command(&[0x1a, layer << 4 | profile, 0, flags, point.byte(), all_keys]);
    r[8] = point.byte();
    if let Some(rapid) = rapid {
        r[9] = rapid.press.byte();
        r[10] = rapid.release.byte();
    }
    r[25] = DEADZONE.byte();
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected(start: &[u8], deadzone: u8) -> Report {
        let mut r = [0; 64];
        r[..start.len()].copy_from_slice(start);
        r[25] = deadzone;
        r
    }

    #[test]
    fn matches_upstream_vectors() {
        // Upstream uses another deadzone here, which the checksum does not cover.
        let rapid = parse_rapid_trigger("0.2,0.4").unwrap();
        assert_eq!(
            set_all_keys((1, 2), Travel(20), Some(rapid)).unwrap(),
            expected(&[26, 33, 0, 128, 19, 1, 0, 48, 19, 1, 3], 36)
        );
        assert_eq!(use_custom(), expected(&[29, 3, 0, 0, 0, 0, 0, 223], 0));
    }

    #[test]
    fn leaves_rapid_trigger_off() {
        assert_eq!(
            set_all_keys((2, 0), Travel(15), None).unwrap(),
            expected(&[26, 2, 0, 0, 14, 1, 0, 212, 14, 0, 0], 36)
        );
        assert!(set_all_keys((3, 0), MIN, None).is_err());
        assert!(set_all_keys((0, 3), MIN, None).is_err());
    }

    #[test]
    fn reads_the_mode() {
        let mut reply = [0; 64];
        reply[..2].copy_from_slice(&[0x9d, 3]);
        assert_eq!(parse_mode(&reply), "custom");
        assert!(!uses_preset(&reply) && !uses_preset(&get_mode()));
        reply[1] = 0;
        assert!(uses_preset(&reply));
        assert_eq!(parse_mode(&reply), "built-in preset (0)");
        assert_eq!(parse_mode(&get_mode()), "not reported by this firmware");
    }

    #[test]
    fn steps_within_limits() {
        assert_eq!(Travel(15).step(true), Travel(16));
        assert_eq!(Travel(15).step(false), Travel(14));
        assert_eq!((MIN.step(false), MAX.step(true)), (MIN, MAX));
        assert_eq!([0, 15, 40].map(Travel::from_tenths), [MIN, Travel(15), MAX]);
    }

    #[test]
    fn parses_travel() {
        assert_eq!(parse_travel("1.5"), Ok(Travel(15)));
        assert_eq!(parse_travel("2"), Ok(Travel(20)));
        assert_eq!(
            (parse_travel("0.2"), parse_travel("3.7")),
            (Ok(MIN), Ok(MAX))
        );
        for bad in [
            "", "0", "0.1", "3.8", "9.9", "1.55", "1,5", "-1", "1.", ".5", "1.5mm", "nan",
        ] {
            assert!(parse_travel(bad).is_err(), "{bad}");
        }
        assert_eq!(Travel(15).to_string(), "1.5 mm");
    }

    #[test]
    fn parses_rapid_trigger() {
        let same = RapidTrigger {
            press: Travel(3),
            release: Travel(3),
        };
        assert_eq!(parse_rapid_trigger("0.3"), Ok(same));
        let different = RapidTrigger {
            press: Travel(2),
            release: Travel(4),
        };
        assert_eq!(parse_rapid_trigger("0.2,0.4"), Ok(different));
        assert!(parse_rapid_trigger("0.2,").is_err());
        assert!(parse_rapid_trigger("0.2,0.3,0.4").is_err());
    }
}
