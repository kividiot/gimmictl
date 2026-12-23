//! Command encoding only, no I/O.
//! Derived from inglorious-core-linux (MIT, see licenses/inglorious-core-linux.txt).

pub type Report = [u8; 64];

pub const FW_KEYBOARD: u8 = 0xf0;
/// Glorious calls this part "RF", also on wired models.
pub const FW_RF: u8 = 0x80;
pub const FW_LED: u8 = 0xae;
const GET_PROFILE: u8 = 0x85;
const SET_POLLING: u8 = 0x04;
const GET_POLLING: u8 = 0x84;
const SET_PROFILE: u8 = 0x05;
const SET_SLEEP: u8 = 0x12;
const GET_SLEEP: u8 = 0x92;

/// The timer is a 16-bit number of seconds; 65535 is reserved.
pub const MAX_SLEEP_MINUTES: u16 = 65534 / 60;

/// (Hz, value sent to the keyboard). RF firmware 200 sends every 125 us, doubled `value` times.
pub const RATES: [(u16, u8); 7] = [
    (8000, 0),
    (4000, 1),
    (2000, 2),
    (1000, 3),
    (500, 4),
    (250, 5),
    (125, 6),
];

/// Puts the checksum of everything before `at` into byte `at`.
pub(crate) fn seal(mut r: Report, at: usize) -> Report {
    r[at] = 255 - r[..at].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    r
}

pub(crate) fn command(bytes: &[u8]) -> Report {
    let mut r = [0; 64];
    r[..bytes.len()].copy_from_slice(bytes);
    seal(r, 7)
}

pub fn get_firmware(which: u8) -> Report {
    command(&[which])
}

pub fn get_profile() -> Report {
    command(&[GET_PROFILE])
}

/// `profile` is 0-based. Always selects the profile's base layer.
pub fn set_profile(profile: u8) -> Result<Report, String> {
    if profile > 2 {
        return Err(format!("invalid profile {profile}"));
    }
    Ok(command(&[SET_PROFILE, profile, 0]))
}

pub fn get_sleep() -> Report {
    command(&[GET_SLEEP])
}

/// Sets the USB timer only; `None` is never. The timers for wireless links are left at 0, which
/// means never, so this must not be sent to wireless models.
pub fn set_sleep(minutes: Option<u16>) -> Result<Report, String> {
    let seconds = match minutes {
        None => 0,
        Some(m) if (1..=MAX_SLEEP_MINUTES).contains(&m) => m * 60,
        Some(_) => {
            return Err(format!(
                "sleep must be 1 to {MAX_SLEEP_MINUTES} minutes, or never"
            ))
        }
    };
    let mut r = command(&[SET_SLEEP]);
    r[16..18].copy_from_slice(&seconds.to_le_bytes());
    r[18..20].copy_from_slice(&[0xff, 0xff]); // deep sleep: maximum, as the official app does
    Ok(r)
}

/// Queries found in RF firmware 200 that the official app never sends. They only copy stored
/// settings into the reply. What they return is not confirmed on a keyboard yet.
pub fn experimental_queries() -> Vec<(String, Report)> {
    let mut queries = vec![
        ("polling (84)".into(), get_polling()),
        ("key lighting (87)".into(), command(&[0x87])),
        ("side lighting (88)".into(), command(&[0x88])),
        ("actuation mode (9d)".into(), command(&[0x9d])),
    ];
    // One byte per key, 64 keys per page.
    for table in 0..4 {
        for page in 0..2 {
            let label = format!("key table {table} page {page} (e5)");
            queries.push((label, command(&[0xe5, table, 1, page])));
        }
    }
    queries
}

/// Seconds until the keyboard sleeps over USB; `None` is never.
pub fn parse_sleep(r: &Report) -> Option<u16> {
    match u16::from_le_bytes([r[9], r[10]]) {
        0 | u16::MAX => None,
        s => Some(s),
    }
}

/// Has a value that is no rate where the answer goes. Firmware that does not know this command sends
/// it back, which would otherwise look like 8000 Hz.
pub fn get_polling() -> Report {
    command(&[GET_POLLING, 0, 0xff])
}

/// The stored polling rate in Hz, or `None` if the firmware does not report it.
pub fn parse_polling(r: &Report) -> Option<u16> {
    RATES.iter().find(|rate| rate.1 == r[2]).map(|rate| rate.0)
}

/// Whether the polling rate may be changed, given the reply about the RF firmware. Version 100 stored
/// 1000 Hz on a GMMK 3 HE 75% ISO, but then stopped responding until it was replugged. Other
/// versions before 200 are unknown.
pub fn can_set_polling(rf_firmware: &Report) -> bool {
    u16::from_le_bytes([rf_firmware[1], rf_firmware[2]]) >= 0x200
}

/// Why this rate must not be set. 8000 Hz is what older firmware runs at, so it does no harm there.
pub fn check_polling(rf_firmware: &Report, hz: u16) -> Result<(), String> {
    if hz == 8000 || can_set_polling(rf_firmware) {
        return Ok(());
    }
    Err(format!(
        "not changing the polling rate: RF firmware {} can stop responding until the keyboard is \
         replugged. This needs version 200 or later",
        parse_firmware(rf_firmware)
    ))
}

/// `profile` is 0-based. The official app sends it too, but RF firmware 200 ignores it and has one
/// rate for the whole keyboard.
pub fn set_polling(profile: u8, hz: u16) -> Result<Report, String> {
    if profile > 2 {
        return Err(format!("invalid profile {profile}"));
    }
    let (_, value) = RATES
        .iter()
        .find(|r| r.0 == hz)
        .ok_or("polling rate must be 8000, 4000, 2000, 1000, 500, 250 or 125")?;
    Ok(command(&[SET_POLLING, profile, *value]))
}

pub fn parse_firmware(r: &Report) -> String {
    format!("{:x}", u16::from_le_bytes([r[1], r[2]]))
}

/// Returns the 0-based active profile.
pub fn parse_profile(r: &Report) -> Result<u8, String> {
    parse_profile_and_layer(r).map(|(profile, _)| profile)
}

/// Both are 0-based.
pub fn parse_profile_and_layer(r: &Report) -> Result<(u8, u8), String> {
    if r[1] > 2 || r[2] > 2 {
        return Err(format!("unexpected profile reply {:02x?}", &r[..8]));
    }
    Ok((r[1], r[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected(bytes: &[u8]) -> Report {
        let mut r = [0; 64];
        r[..bytes.len()].copy_from_slice(bytes);
        r
    }

    // Literal bytes from inglorious-core-linux's tests, not computed here.
    #[test]
    fn matches_upstream_vectors() {
        assert_eq!(
            get_firmware(FW_KEYBOARD),
            expected(&[240, 0, 0, 0, 0, 0, 0, 15])
        );
        assert_eq!(get_firmware(FW_RF), expected(&[128, 0, 0, 0, 0, 0, 0, 127]));
        assert_eq!(get_firmware(FW_LED), expected(&[174, 0, 0, 0, 0, 0, 0, 81]));
        assert_eq!(get_profile(), expected(&[133, 0, 0, 0, 0, 0, 0, 122]));
        assert_eq!(
            set_polling(2, 1000).unwrap(),
            expected(&[4, 2, 3, 0, 0, 0, 0, 246])
        );
    }

    #[test]
    fn profile_and_sleep() {
        assert_eq!(
            set_profile(1).unwrap(),
            expected(&[5, 1, 0, 0, 0, 0, 0, 249])
        );
        assert_eq!(get_sleep(), expected(&[146, 0, 0, 0, 0, 0, 0, 109]));
        let sleep = |lo, hi| {
            expected(&[
                18, 0, 0, 0, 0, 0, 0, 237, 0, 0, 0, 0, 0, 0, 0, 0, lo, hi, 255, 255,
            ])
        };
        assert_eq!(set_sleep(Some(5)).unwrap(), sleep(44, 1));
        assert_eq!(set_sleep(None).unwrap(), sleep(0, 0));
        assert!(set_sleep(Some(MAX_SLEEP_MINUTES)).is_ok());
        assert!(set_sleep(Some(0)).is_err());
        assert!(set_sleep(Some(MAX_SLEEP_MINUTES + 1)).is_err());
        let mut reply = expected(&[146]);
        assert_eq!(parse_sleep(&reply), None);
        reply[9..11].copy_from_slice(&[44, 1]);
        assert_eq!(parse_sleep(&reply), Some(300));
    }

    #[test]
    fn experimental_queries_only_read() {
        for (label, report) in experimental_queries() {
            assert!(
                [0x84, 0x87, 0x88, 0x9d, 0xe5].contains(&report[0]),
                "{label}"
            );
        }
        assert_eq!(
            experimental_queries()[7].1,
            expected(&[0xe5, 1, 1, 1, 0, 0, 0, 23])
        );
    }

    #[test]
    fn protects_old_firmware_from_polling_changes() {
        let version = |high| expected(&[128, 0, high]);
        assert!(check_polling(&version(1), 1000)
            .unwrap_err()
            .contains("RF firmware 100"));
        assert!(check_polling(&version(1), 8000).is_ok());
        assert!(check_polling(&version(2), 1000).is_ok());
        assert_eq!(
            [1, 2, 3].map(|v| can_set_polling(&version(v))),
            [false, true, true]
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(set_profile(3).is_err());
        assert!(set_polling(3, 1000).is_err());
        assert!(set_polling(0, 999).is_err());
        assert!(parse_profile(&expected(&[133, 3, 0])).is_err());
    }

    #[test]
    fn parses_replies() {
        assert_eq!(parse_firmware(&expected(&[240, 0x04, 0x01])), "104");
        assert_eq!(parse_profile(&expected(&[133, 2, 1])), Ok(2));
        assert_eq!(parse_profile_and_layer(&expected(&[133, 2, 1])), Ok((2, 1)));
        assert_eq!(get_polling(), expected(&[132, 0, 255, 0, 0, 0, 0, 124]));
        assert_eq!(parse_polling(&get_polling()), None); // only echoed
        for (hz, value) in RATES {
            assert_eq!(8000 >> value, hz);
            assert_eq!(parse_polling(&expected(&[132, 0, value])), Some(hz));
        }
    }
}
