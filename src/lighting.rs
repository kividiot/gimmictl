//! Built-in lighting effects. Layout derived from inglorious-core-linux
//! (MIT, see licenses/inglorious-core-linux.txt).
use crate::protocol::{seal, Report};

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
