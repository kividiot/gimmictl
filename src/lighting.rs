//! Built-in lighting effects. Layout derived from inglorious-core-linux
//! (MIT, see licenses/inglorious-core-linux.txt).
use crate::protocol::{command, seal, Report};
use std::fmt;

#[derive(Debug, PartialEq)]
pub struct Effect {
    pub name: &'static str,
    code: u8,
    /// False for effects that always use the keyboard's own colours.
    pub takes_color: bool,
}

const fn effect(name: &'static str, code: u8, takes_color: bool) -> Effect {
    Effect {
        name,
        code,
        takes_color,
    }
}

pub const EFFECTS: [Effect; 19] = [
    effect("off", 0, false),
    effect("glorious", 1, false),
    effect("wave1", 2, true),
    effect("wave2", 3, true),
    effect("spiral", 4, true),
    effect("acid", 5, false),
    effect("breathing", 6, true),
    effect("solid", 7, true),
    effect("ripple", 8, true),
    effect("pass-without-trace", 9, true),
    effect("fast-run", 10, true),
    effect("matrix2", 11, true),
    effect("matrix3", 12, true),
    effect("rainbow", 13, false),
    effect("heartbeat", 14, false),
    effect("digital-times", 15, true),
    effect("kamehameha", 16, true),
    effect("pingpong", 17, true),
    effect("surmount", 18, true),
];

const STEPS: u16 = 20;
const MULTICOLOR: u8 = 8;
const CUSTOM_COLOR: u8 = 9;

#[derive(Clone, Copy)]
pub enum Zone {
    Keys = 7,
    Sides = 8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    pub effect: &'static Effect,
    /// `None` lets the effect cycle through colours.
    pub color: Option<[u8; 3]>,
    pub speed: u8,
    pub brightness: u8,
}

impl Lighting {
    pub fn new(
        name: &str,
        color: Option<[u8; 3]>,
        speed: u8,
        brightness: u8,
    ) -> Result<Self, String> {
        let effect = EFFECTS
            .iter()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("unknown effect '{name}' (see `gimmictl effects`)"))?;
        if color.is_some() && !effect.takes_color {
            return Err(format!("effect '{name}' does not take a color"));
        }
        if color.is_none() && name == "solid" {
            return Err("effect 'solid' needs --color".into());
        }
        if speed > 100 || brightness > 100 {
            return Err("speed and brightness must be 0 to 100".into());
        }
        Ok(Self {
            effect,
            color,
            speed,
            brightness,
        })
    }

    pub fn report(&self, zone: Zone) -> Report {
        let steps = |percent: u8| (percent as u16 * STEPS).div_ceil(100) as u8;
        let [red, green, blue] = self.color.unwrap_or([180; 3]);
        let mut r = [0; 64];
        r[..8].copy_from_slice(&[
            zone as u8,
            self.effect.code,
            STEPS as u8 - steps(self.speed), // the keyboard wants a delay
            steps(self.brightness),
            if self.color.is_some() {
                CUSTOM_COLOR
            } else {
                MULTICOLOR
            },
            red,
            green,
            blue,
        ]);
        seal(r, 8)
    }
}

/// The lighting of one zone as the keyboard stores it: effect, delay, brightness, color mode and
/// RGB. Kept as is, so that anything the keyboard had can be put back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stored([u8; 7]);

/// Asks for the lighting of the active profile. The official app never does this.
pub fn get_stored(zone: Zone) -> Report {
    command(&[zone as u8 | 0x80])
}

impl Stored {
    pub fn from_reply(zone: Zone, reply: &Report) -> Result<Self, String> {
        // Firmware that does not know a command sends it back.
        if reply[..8] == get_stored(zone)[..8] {
            return Err("this firmware does not report its lighting".into());
        }
        Self::new(std::array::from_fn(|i| reply[i + 1]))
    }

    fn new(bytes: [u8; 7]) -> Result<Self, String> {
        let [effect, delay, brightness, ..] = bytes;
        if effect as usize >= EFFECTS.len() || delay > STEPS as u8 || brightness > STEPS as u8 {
            return Err(format!("unexpected lighting {bytes:02x?}"));
        }
        Ok(Self(bytes))
    }

    pub fn report(&self, zone: Zone) -> Report {
        let mut r = [0; 64];
        r[0] = zone as u8;
        r[1..8].copy_from_slice(&self.0);
        seal(r, 8)
    }

    /// `None` if this tool has no words for it.
    pub fn lighting(&self) -> Option<Lighting> {
        let [effect, delay, brightness, mode, rgb @ ..] = self.0;
        let effect = &EFFECTS[effect as usize];
        let color = match mode & 0x0f {
            _ if !effect.takes_color => None,
            MULTICOLOR => None,
            CUSTOM_COLOR => Some(rgb),
            _ => return None,
        };
        let percent = |steps: u8| steps * (100 / STEPS as u8);
        let speed = percent(STEPS as u8 - delay);
        Lighting::new(effect.name, color, speed, percent(brightness)).ok()
    }

    /// Looks the same, even if unused bytes differ.
    pub fn matches(&self, other: &Self) -> bool {
        self == other || self.lighting().is_some_and(|l| Some(l) == other.lighting())
    }
}

impl From<&Lighting> for Stored {
    fn from(lighting: &Lighting) -> Self {
        let report = lighting.report(Zone::Keys);
        Self(std::array::from_fn(|i| report[i + 1]))
    }
}

impl fmt::Display for Stored {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Some(l) = self.lighting() else {
            return write!(f, "{} ({:02x?})", EFFECTS[self.0[0] as usize].name, self.0);
        };
        write!(f, "{}", l.effect.name)?;
        if let Some([r, g, b]) = l.color {
            write!(f, " {r:02x}{g:02x}{b:02x}")?;
        }
        write!(f, ", speed {}%, brightness {}%", l.speed, l.brightness)
    }
}

/// The lighting of both zones as text, for a file.
pub fn to_file(keys: &Stored, sides: &Stored) -> String {
    let line = |s: &Stored| s.0.map(|b| format!("{b:02x}")).join(" ");
    format!(
        "# gimmictl lighting\n# keys: {keys}\n# sides: {sides}\nkeys = {}\nsides = {}\n",
        line(keys),
        line(sides)
    )
}

/// Returns keys and sides.
pub fn from_file(text: &str) -> Result<(Stored, Stored), String> {
    let zone = |name: &str| {
        let value = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .ok_or_else(|| format!("no line for {name}"))?
            .1;
        let bytes: Vec<u8> = value
            .split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).map_err(|e| format!("{name}: {e}")))
            .collect::<Result<_, _>>()?;
        let bytes = bytes
            .try_into()
            .map_err(|_| format!("{name}: expected 7 bytes"))?;
        Stored::new(bytes)
    };
    Ok((zone("keys")?, zone("sides")?))
}

pub fn parse_color(s: &str) -> Result<[u8; 3], String> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected a color like ff8800".into());
    }
    let value = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
    let [_, r, g, b] = value.to_be_bytes();
    Ok([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_effects() {
        // Worked out by hand from the documented layout.
        let l = Lighting::new("breathing", Some([10, 20, 30]), 51, 1).unwrap();
        assert_eq!(l.report(Zone::Keys)[..9], [7, 6, 9, 1, 9, 10, 20, 30, 163]);
        assert_eq!(l.report(Zone::Sides)[..9], [8, 6, 9, 1, 9, 10, 20, 30, 162]);
        assert!(l.report(Zone::Keys)[9..].iter().all(|b| *b == 0));
        let l = Lighting::new("rainbow", None, 100, 0).unwrap();
        assert_eq!(l.report(Zone::Keys)[..5], [7, 13, 0, 0, 8]);
    }

    fn reply(start: &[u8]) -> Report {
        let mut r = [0; 64];
        r[..start.len()].copy_from_slice(start);
        r
    }

    #[test]
    fn reads_stored_lighting() {
        // As answered by a GMMK 3 HE 75% ISO.
        let glorious = reply(&[0x87, 1, 0x0a, 0x14, 8, 0xb4, 0xb4, 0xb4]);
        let stored = Stored::from_reply(Zone::Keys, &glorious).unwrap();
        assert_eq!(
            stored.lighting(),
            Lighting::new("glorious", None, 50, 100).ok()
        );
        assert_eq!(stored.to_string(), "glorious, speed 50%, brightness 100%");
        assert_eq!(get_stored(Zone::Sides)[..8], [0x88, 0, 0, 0, 0, 0, 0, 0x77]);

        let echo = get_stored(Zone::Keys);
        assert!(Stored::from_reply(Zone::Keys, &echo).is_err());
        assert!(Stored::from_reply(Zone::Keys, &reply(&[0x87, 19])).is_err());
        assert!(Stored::from_reply(Zone::Keys, &reply(&[0x87, 1, 21])).is_err());
    }

    #[test]
    fn stored_lighting_survives_a_round_trip() {
        for effect in &EFFECTS {
            let color = effect.takes_color.then_some([1, 2, 3]);
            let lighting = Lighting::new(effect.name, color, 35, 80).unwrap();
            let stored = Stored::from(&lighting);
            assert_eq!(stored.lighting(), Some(lighting.clone()));
            for zone in [Zone::Keys, Zone::Sides] {
                assert_eq!(stored.report(zone), lighting.report(zone));
            }
        }
    }

    #[test]
    fn matching_ignores_unused_bytes() {
        let stored = |rgb: [u8; 3]| Stored([13, 10, 20, 8, rgb[0], rgb[1], rgb[2]]);
        assert!(stored([0; 3]).matches(&stored([180; 3])));
        assert!(!stored([0; 3]).matches(&Stored([1, 10, 20, 8, 0, 0, 0])));
    }

    #[test]
    fn files_keep_every_byte() {
        // A color mode this tool does not know.
        let (keys, sides) = (Stored([2, 10, 20, 0x13, 1, 2, 255]), Stored([0; 7]));
        assert_eq!(from_file(&to_file(&keys, &sides)), Ok((keys, sides)));
        for bad in [
            "",
            "keys = 01 0a 14 08 b4 b4 b4",
            "keys = 01\nsides = 01",
            "keys = 01 0a 14 08 b4 b4 zz\nsides = 01 0a 14 08 b4 b4 b4",
            "keys = 63 0a 14 08 b4 b4 b4\nsides = 01 0a 14 08 b4 b4 b4",
        ] {
            assert!(from_file(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn effect_codes_match_their_position() {
        assert!(EFFECTS
            .iter()
            .enumerate()
            .all(|(i, e)| e.code as usize == i));
    }

    #[test]
    fn rejects_bad_settings() {
        assert!(Lighting::new("nope", None, 50, 50).is_err());
        assert!(Lighting::new("rainbow", Some([0; 3]), 50, 50).is_err());
        assert!(Lighting::new("solid", None, 50, 50).is_err());
        assert!(Lighting::new("wave1", None, 101, 50).is_err());
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("ff8800"), Ok([255, 136, 0]));
        assert_eq!(parse_color("#FF8800"), Ok([255, 136, 0]));
        assert!(parse_color("+f8800").is_err());
        assert!(parse_color("ff88").is_err());
    }
}
