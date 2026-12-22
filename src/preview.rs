//! Draws the chosen lighting on a small keyboard in the terminal. Only an impression: the real
//! effects run in the keyboard's firmware. Most of these follow a description by someone watching
//! a GMMK 3 HE 75% ISO; `caption` says which do not.
use crate::ZoneArg;
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub type Rgb = [f32; 3];

/// A 75% board is 16 units wide.
const UNITS: u16 = 16;
/// One column of side light and one of space at each end. The side lights follow the keys, as seen
/// on a GMMK 3 HE 75% ISO: their own setting is stored but shows nothing there.
const SIDE: u16 = 2;
/// Key widths per row, as (count, units).
const ROWS: [&[(u8, f32)]; 6] = [
    &[(16, 1.0)],
    &[(13, 1.0), (1, 2.0), (1, 1.0)],
    &[(1, 1.5), (12, 1.0), (1, 1.5), (1, 1.0)],
    &[(1, 1.75), (12, 1.0), (1, 1.25), (1, 1.0)],
    &[(1, 1.25), (11, 1.0), (1, 1.75), (2, 1.0)],
    &[(3, 1.25), (1, 6.25), (6, 1.0)],
];
const UNLIT: Rgb = [0.13; 3];

/// How large the keyboard is drawn.
#[derive(Clone, Copy)]
pub struct Scale {
    /// Columns per key unit.
    unit: u16,
    /// Lines per row of keys.
    lines: u16,
}

/// The largest first.
pub const SCALES: [Scale; 4] = [
    Scale { unit: 6, lines: 2 },
    Scale { unit: 5, lines: 2 },
    Scale { unit: 4, lines: 2 },
    Scale { unit: 3, lines: 1 },
];

impl Scale {
    pub const fn width(self) -> u16 {
        self.unit * UNITS + 2 * SIDE
    }

    pub const fn height(self) -> u16 {
        self.lines * ROWS.len() as u16
    }

    pub fn is_large(self) -> bool {
        self.lines > 1
    }
}

pub struct Preview<'a> {
    pub effect: &'a str,
    /// `None` is multicolored.
    pub color: Option<[u8; 3]>,
    pub speed: u8,
    pub brightness: u8,
    pub zone: ZoneArg,
    /// Seconds.
    pub time: f32,
}

/// Says how far the preview of an effect can be trusted.
pub fn caption(effect: &str) -> &'static str {
    match effect {
        "glorious" | "surmount" => " Preview of the colors only ",
        "spiral" | "ripple" => " Preview, the real effect may look different ",
        "fast-run" | "pass-without-trace" => " Preview, as if keys were being pressed ",
        _ => " Preview ",
    }
}

/// Every key as (row, center), with the center from 0 to 1 across the board.
fn keys() -> impl Iterator<Item = (usize, f32)> {
    ROWS.iter().enumerate().flat_map(|(y, row)| {
        let widths = row
            .iter()
            .flat_map(|&(n, w)| std::iter::repeat_n(w, n as usize));
        widths.scan(0.0, move |left, w| {
            let center = (*left + w / 2.0) / UNITS as f32;
            *left += w;
            Some((y, center))
        })
    })
}

/// Repeatable noise from 0 to 1.
fn noise(a: f32, b: f32, c: f32) -> f32 {
    ((a * 12.9898 + b * 78.233 + c * 37.719).sin() * 43758.547).rem_euclid(1.0)
}

/// A saturated color; `hue` wraps around at 1.
fn hue(hue: f32) -> Rgb {
    [0.0, 2.0 / 3.0, 1.0 / 3.0]
        .map(|shift| (((hue + shift).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0))
}

pub fn to_color(rgb: Rgb) -> Color {
    let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
    Color::Rgb(r, g, b)
}

/// How lit a key is by pretend key presses. `glow` gets the distance to the pressed key along its
/// row and the age of the press from 0 to 1.
fn pressed(x: f32, y: f32, t: f32, glow: impl Fn(f32, f32) -> f32) -> f32 {
    let presses = t * 3.0;
    let recent = 3;
    (0..recent)
        .filter_map(|back| {
            let number = presses.floor() - back as f32;
            let age = (presses - number) / recent as f32;
            let pick = noise(number, 1.0, 2.0) * keys().count() as f32;
            let (row, center) = keys().nth(pick as usize)?;
            let same_row = (y * (ROWS.len() - 1) as f32 - row as f32).abs() < 0.5;
            same_row.then(|| glow((x - center).abs(), age))
        })
        .fold(0.0, f32::max)
}

/// The flowing rainbow used for decoration. Mixed with some `white` from 0 to 1, to stay readable.
pub fn rainbow(position: f32, time: f32, white: f32) -> Rgb {
    hue(position - time * 0.15).map(|v| white + (1.0 - white) * v)
}

impl Preview<'_> {
    /// `x` and `y` run from 0 to 1 across the board.
    fn color_at(&self, x: f32, y: f32) -> Rgb {
        let t = self.time * (0.1 + self.speed as f32 / 100.0);
        let wave = |phase: f32| 0.5 + 0.5 * (phase * std::f32::consts::TAU).cos();
        let (dx, dy) = (x - 0.5, (y - 0.5) * 0.4);
        // Where in the cycle this key is, and how bright.
        let (phase, level) = match self.effect {
            "off" => return UNLIT,
            "breathing" => ((t * 0.5).floor() * 0.17, wave(t * 0.5 + 0.5)),
            // Holds a color, then fades to the next.
            "acid" => {
                let step = t * 1.5;
                let fade = ((step.fract() - 0.5) * 2.0).max(0.0);
                ((step.floor() + fade) / 6.0, 1.0)
            }
            // Bands that lean like a backslash.
            "wave1" => {
                let band = x - y * 0.35 - t;
                (band, wave(band))
            }
            "wave2" => (x - t, wave(x - t)),
            "rainbow" => (y - t, 1.0),
            "heartbeat" => {
                let curve = wave(x - t);
                (x - t, (1.0 - (y - curve).abs() * 3.5).max(0.0))
            }
            "digital-times" | "matrix2" | "matrix3" => {
                let share = match self.effect {
                    "digital-times" => 0.3,
                    "matrix2" => 0.4,
                    _ => 0.7,
                };
                let blink = (t * 6.0).floor();
                let lit = noise(x, y, blink) < share;
                (noise(y, x, blink), if lit { 1.0 } else { 0.0 })
            }
            // A swirl that closes in on the middle and opens up again.
            "kamehameha" => {
                let radius = dx.hypot(dy) * 2.0;
                let front = (t.rem_euclid(2.0) - 1.0).abs();
                let arm = wave(dy.atan2(dx) / std::f32::consts::TAU + radius - t * 2.0);
                (
                    radius - t,
                    (1.0 - (radius - front).abs() * 2.0).max(0.0) * (0.2 + 0.8 * arm),
                )
            }
            "fast-run" => {
                // Two lights run outwards from the key.
                let glow = |distance: f32, age: f32| {
                    (1.0 - (distance - age).abs() * 12.0).max(0.0) * (1.0 - age * 0.5)
                };
                (x, pressed(x, y, t, glow))
            }
            "pass-without-trace" => {
                let glow = |distance: f32, age: f32| if distance < 0.001 { 1.0 - age } else { 0.0 };
                (x, pressed(x, y, t, glow))
            }
            "spiral" => {
                let turn = dy.atan2(dx) / std::f32::consts::TAU + dx.hypot(dy) - t;
                (turn, wave(turn))
            }
            "ripple" => {
                let ring = dx.hypot(dy) * 2.0 - t;
                (ring, wave(ring).powi(3))
            }
            "pingpong" => {
                let ball = 1.0 - ((t * 2.0).rem_euclid(2.0) - 1.0).abs();
                (ball, (1.0 - (x - ball).abs() * 5.0).max(0.0))
            }
            _ => (x, 1.0),
        };
        // Multicolored waves change hue; single-color ones change in brightness.
        let moving_hue = matches!(self.effect, "wave1" | "wave2" | "spiral");
        let (base, level) = match self.color {
            Some(c) => (c.map(|v| v as f32 / 255.0), level),
            None => (hue(phase), if moving_hue { 1.0 } else { level }),
        };
        let level = level * self.brightness as f32 / 100.0;
        std::array::from_fn(|i| UNLIT[i] + (base[i] - UNLIT[i]) * level)
    }

    /// Does nothing if there is no room.
    pub fn draw(&self, scale: Scale, area: Rect, buf: &mut Buffer) {
        if area.width < scale.width() || area.height < scale.height() {
            return;
        }
        let lit = self.zone != ZoneArg::Sides;
        // The last line of a key is a bit shorter, which leaves a gap below it.
        let (side, last) = if scale.is_large() {
            ("█", "▀")
        } else {
            ("┃", "▇")
        };
        let mut put = |x: u16, y: u16, symbol, at: f32| {
            let down = (y / scale.lines) as f32 / (ROWS.len() - 1) as f32;
            let color = if lit { self.color_at(at, down) } else { UNLIT };
            buf[(area.x + x, area.y + y)]
                .set_symbol(symbol)
                .set_fg(to_color(color));
        };
        for y in 0..scale.height() {
            put(0, y, side, 0.0);
            put(scale.width() - 1, y, side, 1.0);
            let is_last = y % scale.lines == scale.lines - 1;
            let symbol = if is_last { last } else { "█" };
            let mut left = 0.0;
            for &(count, units) in ROWS[(y / scale.lines) as usize] {
                for _ in 0..count {
                    let right = left + units;
                    let [from, to] = [left, right].map(|v| (v * scale.unit as f32).round() as u16);
                    for x in from..to - 1 {
                        put(SIDE + x, y, symbol, (left + right) / 2.0 / UNITS as f32);
                    }
                    left = right;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gimmictl::lighting::EFFECTS;

    fn preview(effect: &str) -> Preview<'_> {
        Preview {
            effect,
            color: None,
            speed: 100,
            brightness: 100,
            zone: ZoneArg::All,
            time: 0.0,
        }
    }

    #[test]
    fn rows_are_equally_wide() {
        for row in ROWS {
            assert_eq!(
                row.iter().map(|(n, w)| *n as f32 * w).sum::<f32>(),
                UNITS as f32
            );
        }
    }

    #[test]
    fn hues() {
        assert_eq!(hue(0.0), [1.0, 0.0, 0.0]);
        for (h, brightest) in [(1.0 / 3.0, 1), (2.0 / 3.0, 2), (1.0, 0)] {
            let rgb = hue(h);
            assert!(
                rgb[brightest] > 0.99 && rgb.iter().sum::<f32>() < 1.01,
                "{h}: {rgb:?}"
            );
        }
    }

    /// All keys, `time` seconds in.
    fn board(effect: &str, time: f32) -> Vec<Rgb> {
        let p = Preview {
            time,
            ..preview(effect)
        };
        keys()
            .map(|(row, x)| p.color_at(x, row as f32 / (ROWS.len() - 1) as f32))
            .collect()
    }

    #[test]
    fn animates_all_effects_with_a_known_look() {
        for e in &EFFECTS {
            let still = matches!(e.name, "off" | "solid" | "glorious" | "surmount");
            let moved = (1..40).any(|i| board(e.name, i as f32 * 0.1) != board(e.name, 0.0));
            assert_eq!(moved, !still, "{}", e.name);
        }
    }

    #[test]
    fn moves_the_way_the_keyboard_does() {
        let at = |effect, x, y, time| {
            Preview {
                time,
                ..preview(effect)
            }
            .color_at(x, y)
        };
        let near = |a: Rgb, b: Rgb| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        let dt = 0.2 / 1.1; // moves 0.2 of the board at full speed
                            // Left to right, and the same from top to bottom.
        assert!(near(at("wave2", 0.3, 0.0, 0.0), at("wave2", 0.5, 1.0, dt)));
        // Left to right, further right at the bottom.
        assert!(near(at("wave1", 0.3, 0.0, 0.0), at("wave1", 0.5, 0.0, dt)));
        assert!(near(
            at("wave1", 0.3, 0.0, 0.0),
            at("wave1", 0.65, 1.0, 0.0)
        ));
        // Top to bottom.
        assert!(near(
            at("rainbow", 0.1, 0.3, 0.0),
            at("rainbow", 0.9, 0.5, dt)
        ));
        // The whole board has one color.
        assert!(near(at("acid", 0.1, 0.1, 0.7), at("acid", 0.9, 0.9, 0.7)));
        // Left to right.
        assert!(near(
            at("heartbeat", 0.3, 0.4, 0.0),
            at("heartbeat", 0.5, 0.4, dt)
        ));
    }

    #[test]
    fn blinking_effects_light_the_right_share_of_keys() {
        for (effect, share) in [("digital-times", 0.3), ("matrix2", 0.4), ("matrix3", 0.7)] {
            let keys: Vec<_> = (0..50)
                .flat_map(|i| board(effect, i as f32 * 0.3))
                .collect();
            let lit = keys.iter().filter(|c| **c != UNLIT).count() as f32 / keys.len() as f32;
            assert!((lit - share).abs() < 0.03, "{effect}: {lit}");
        }
    }

    #[test]
    fn pass_without_trace_lights_only_pressed_keys() {
        for i in 0..50 {
            let lit = board("pass-without-trace", i as f32 * 0.1)
                .iter()
                .filter(|c| **c != UNLIT)
                .count();
            assert!((1..=3).contains(&lit), "{lit}");
        }
    }

    #[test]
    fn follows_color_brightness_and_zone() {
        let red = Preview {
            color: Some([255, 0, 0]),
            ..preview("solid")
        };
        assert_eq!(to_color(red.color_at(0.5, 0.5)), Color::Rgb(255, 0, 0));
        let dark = Preview {
            brightness: 0,
            ..preview("rainbow")
        };
        assert_eq!(dark.color_at(0.5, 0.5), UNLIT);
        assert_eq!(preview("off").color_at(0.5, 0.5), UNLIT);

        let red = Color::Rgb(255, 0, 0);
        for scale in SCALES {
            let area = Rect::new(0, 0, scale.width(), scale.height());
            for (zone, expected) in [
                (ZoneArg::All, red),
                (ZoneArg::Keys, red),
                (ZoneArg::Sides, to_color(UNLIT)),
            ] {
                let mut buf = Buffer::empty(area);
                Preview {
                    color: Some([255, 0, 0]),
                    zone,
                    ..preview("solid")
                }
                .draw(scale, area, &mut buf);
                assert_eq!(buf[(0, 0)].fg, expected);
                assert_eq!(buf[(SIDE, 0)].fg, expected);
                assert_eq!(buf[(SIDE, area.height - 1)].fg, expected);
            }
        }
    }
}
