//! The terminal app. The keyboard needs about half a second per command, so a worker thread
//! talks to it while this one keeps drawing. What it looks like is in `look_a` and
//! `look_b`.
mod look_a;
mod look_b;

use crate::{
    describe_actuation, describe_device, hex, info_queries, open_keyboard,
    preview::{Preview, Scale, SCALES},
    zone_label, ZoneArg,
};
use gimmictl::{
    actuation::{self, RapidTrigger, Travel},
    device::Keyboard,
    lighting::{self, parse_color, Effect, Lighting, Stored, Zone, EFFECTS},
    protocol as p,
};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::Rect,
    text::Line,
    Frame,
};
use std::{
    sync::mpsc::{channel, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
const TICK: Duration = Duration::from_millis(50);
const STEP: u8 = 5;
const SCREENS: [&str; 4] = ["Lighting", "Profiles", "Actuation", "Device"];
const TRAVEL_ROWS: [&str; 4] = ["Registers at", "Rapid trigger", "  Press", "  Release"];
const SIDES_NOTE: &str = "On the 75% ISO, side lights follow the keys instead.";
const NEEDS_RAPID: &str = "turn on rapid trigger first";
/// The first one matters most, in case there is no room for all.
const TRAVEL_NOTES: [&str; 3] = [
    "Applies to all keys. Shows defaults: gimmictl cannot read the current values.",
    "Lower registers sooner, higher needs a deeper press.",
    "Rapid trigger releases and presses again on small movements.",
];
const DRY_RUN_NOTE: &str = "dry run, nothing is sent";
const NO_DEVICE_NOTE: &str = "Nothing read from a keyboard yet.";
const DEVICE_NOTE: &str =
    "Polling rate and sleep timer: see `gimmictl help polling` and `help sleep`.";
const PALETTE: [[u8; 3]; 9] = [
    [0xff, 0xff, 0xff],
    [0xff, 0x00, 0x00],
    [0xff, 0x88, 0x00],
    [0xff, 0xff, 0x00],
    [0x00, 0xff, 0x00],
    [0x00, 0xff, 0xff],
    [0x30, 0x60, 0xff],
    [0x88, 0x00, 0xff],
    [0xff, 0x00, 0xff],
];

#[derive(Debug, PartialEq)]
enum Request {
    Refresh,
    Profile(u8),
    Light(Lighting, ZoneArg),
    Actuation(Travel, Option<RapidTrigger>),
}

type Row = (&'static str, String);

enum Update {
    Info {
        rows: Vec<Row>,
        profile: Option<u8>,
        lighting: Option<OnKeyboard>,
    },
    /// The profile, 0-based, and its lighting.
    Profile(u8, Option<OnKeyboard>),
    /// The profile the lighting was stored in, what was sent, and what the keyboard has now.
    Lit(u8, Lighting, ZoneArg, Option<OnKeyboard>),
    /// The same for actuation.
    Actuated(u8, Travel, Option<RapidTrigger>),
    /// What a dry run would have sent.
    Dry(Vec<String>),
    Failed(String),
}

/// How the app is drawn. Temporary, to compare two designs. To drop one: delete its file, this enum
/// and the `--look` option.
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Look {
    /// Keycaps
    A,
    /// Heads-up display
    B,
}

impl Look {
    fn draw(self, app: &App, frame: &mut Frame) {
        match self {
            Self::A => look_a::draw(app, frame),
            Self::B => look_b::draw(app, frame),
        }
    }
}

pub fn run(dry_run: bool, allow_untested: bool, look: Look) -> Result<(), String> {
    let (requests, inbox) = channel();
    let (outbox, updates) = channel();
    let mut terminal = ratatui::try_init().map_err(|e| format!("cannot use the terminal: {e}"))?;
    let worker = thread::spawn(move || {
        for request in inbox {
            let update = if dry_run {
                dry(&request)
            } else {
                handle(&request, allow_untested).unwrap_or_else(Update::Failed)
            };
            if outbox.send(update).is_err() {
                break;
            }
        }
    });
    let mut app = App::new(dry_run);
    // Other terminals would show the wrong colors.
    app.rgb = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
        && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let result = event_loop(&mut terminal, look, &mut app, &requests, &updates);
    ratatui::restore();
    // Let a command that is under way finish, so the keyboard is not left half changed.
    drop(requests);
    worker.join().map_err(|_| "the keyboard thread crashed")?;
    result
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    look: Look,
    app: &mut App,
    requests: &Sender<Request>,
    updates: &Receiver<Update>,
) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let submit = |app: &mut App, request| {
        app.busy = true;
        requests.send(request).map_err(|e| e.to_string())
    };
    submit(app, Request::Refresh)?;
    let start = Instant::now();
    loop {
        app.clock = start.elapsed().as_secs_f32();
        if app.animate {
            app.time = app.clock;
        }
        terminal.draw(|frame| look.draw(app, frame)).map_err(io)?;
        if event::poll(TICK).map_err(io)? {
            if let Event::Key(key) = event::read().map_err(io)? {
                if key.kind != KeyEventKind::Release {
                    if let Some(request) = app.on_key(key) {
                        submit(app, request)?;
                    }
                }
            }
        }
        match updates.try_recv() {
            Ok(update) => app.on_update(update),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err("the keyboard thread stopped".into()),
        }
        if app.quit {
            return Ok(());
        }
    }
}

/// What the keyboard reports for the active profile.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OnKeyboard {
    keys: Stored,
    sides: Stored,
}

impl OnKeyboard {
    /// `None` if the firmware does not report it.
    fn read(keyboard: &Keyboard) -> Result<Option<Self>, String> {
        let read = |zone| {
            keyboard
                .query(&lighting::get_stored(zone))
                .map(|reply| Stored::from_reply(zone, &reply).ok())
        };
        Ok(read(Zone::Keys)?
            .zip(read(Zone::Sides)?)
            .map(|(keys, sides)| Self { keys, sides }))
    }

    fn has(&self, lighting: &Lighting, zone: ZoneArg) -> bool {
        let wanted = Stored::from(lighting);
        zone.zones().iter().all(|zone| match zone {
            Zone::Keys => self.keys.matches(&wanted),
            Zone::Sides => self.sides.matches(&wanted),
        })
    }
}

/// Runs on the worker thread. Opens the keyboard each time, so replugging it is no problem.
fn handle(request: &Request, allow_untested: bool) -> Result<Update, String> {
    let (found, keyboard) = open_keyboard(allow_untested, *request != Request::Refresh)?;
    let active = || p::parse_profile(&keyboard.query(&p::get_profile())?);
    match request {
        Request::Refresh => {
            let mut rows = Vec::from(describe_device(&found));
            let mut profile = None;
            let mut answers = 0;
            let (mut keys, mut sides) = (None, None);
            for (label, query, show) in &info_queries() {
                rows.push((
                    label,
                    match keyboard.query(query) {
                        Ok(reply) => {
                            answers += 1;
                            if *query == p::get_profile() {
                                profile = p::parse_profile(&reply).ok();
                            } else if *query == lighting::get_stored(Zone::Keys) {
                                keys = Stored::from_reply(Zone::Keys, &reply).ok();
                            } else if *query == lighting::get_stored(Zone::Sides) {
                                sides = Stored::from_reply(Zone::Sides, &reply).ok();
                            }
                            show(&reply)
                        }
                        Err(e) => format!("no answer ({e})"),
                    },
                ));
            }
            if answers == 0 {
                return Err("the keyboard did not answer".into());
            }
            let lighting = keys
                .zip(sides)
                .map(|(keys, sides)| OnKeyboard { keys, sides });
            Ok(Update::Info {
                rows,
                profile,
                lighting,
            })
        }
        Request::Profile(wanted) => {
            keyboard.send(&p::set_profile(*wanted)?)?;
            let now = active()?;
            if now != *wanted {
                return Err(format!("the keyboard stayed on profile {}", now + 1));
            }
            Ok(Update::Profile(now, OnKeyboard::read(&keyboard)?))
        }
        Request::Light(lighting, zone) => {
            // Ask first: the profile can also be switched on the keyboard itself.
            let profile = active()?;
            for zone in zone.zones() {
                keyboard.send(&lighting.report(*zone))?;
            }
            let now = OnKeyboard::read(&keyboard)?;
            Ok(Update::Lit(profile, lighting.clone(), *zone, now))
        }
        Request::Actuation(point, rapid) => {
            let active = p::parse_profile_and_layer(&keyboard.query(&p::get_profile())?)?;
            let report = actuation::set_all_keys(active, *point, *rapid)?;
            keyboard.send(&actuation::use_custom())?;
            keyboard.send(&report)?;
            Ok(Update::Actuated(active.0, *point, *rapid))
        }
    }
}

fn dry(request: &Request) -> Update {
    let line = |label: &str, report: &p::Report| format!("would send {label}: {}", hex(report));
    let query = line("active profile query", &p::get_profile());
    Update::Dry(match request {
        Request::Refresh => info_queries().iter().map(|(l, r, _)| line(l, r)).collect(),
        Request::Profile(n) => match p::set_profile(*n) {
            Ok(report) => vec![line("profile change", &report), query],
            Err(e) => return Update::Failed(e),
        },
        // Reading the result back is left out here.
        Request::Light(lighting, zone) => std::iter::once(query)
            .chain(
                zone.zones()
                    .iter()
                    .map(|z| line(zone_label(*z), &lighting.report(*z))),
            )
            .collect(),
        // As if the keyboard answered profile 1, layer 1.
        Request::Actuation(point, rapid) => match actuation::set_all_keys((0, 0), *point, *rapid) {
            Ok(report) => vec![
                query,
                line("custom actuation", &actuation::use_custom()),
                line("actuation", &report),
            ],
            Err(e) => return Update::Failed(e),
        },
    })
}

fn hex_color([r, g, b]: [u8; 3]) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

fn describe(lighting: &Lighting, zone: ZoneArg) -> String {
    let color = lighting
        .color
        .map(|c| format!(" {}", hex_color(c)))
        .unwrap_or_default();
    format!("{}{color} on {}", lighting.effect.name, zone_name(zone))
}

fn zone_name(zone: ZoneArg) -> &'static str {
    match zone {
        ZoneArg::All => "keys + sides",
        ZoneArg::Keys => "keys",
        ZoneArg::Sides => "sides",
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Setting {
    Color,
    Speed,
    Brightness,
    Zone,
}

const SETTINGS: [Setting; 4] = [
    Setting::Color,
    Setting::Speed,
    Setting::Brightness,
    Setting::Zone,
];

impl Setting {
    fn name(self) -> &'static str {
        match self {
            Setting::Color => "Color",
            Setting::Speed => "Speed",
            Setting::Brightness => "Brightness",
            Setting::Zone => "Lights",
        }
    }
}

/// The part of the screen the arrow keys work in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pane {
    /// The row of screens at the top.
    Tabs,
    /// The effect list, or the only pane of the other screens.
    Main,
    Settings,
}

struct App {
    dry_run: bool,
    screen: usize,
    pane: Pane,
    effect: usize,
    setting: usize,
    color: [u8; 3],
    multicolor: bool,
    speed: u8,
    brightness: u8,
    zone: ZoneArg,
    /// Hex digits typed so far, while entering a color.
    typing: Option<String>,
    selected_profile: u8,
    active_profile: Option<u8>,
    rows: Vec<Row>,
    /// The lighting of the active profile.
    on_keyboard: Option<OnKeyboard>,
    /// Index into `TRAVEL_ROWS`.
    travel_row: usize,
    point: Travel,
    rapid_on: bool,
    rapid: RapidTrigger,
    /// Actuation set by this run, per profile. This tool cannot read it back.
    actuated: [Option<(Travel, Option<RapidTrigger>)>; 3],
    /// Seconds since the start; `time` stands still while animations are off.
    clock: f32,
    time: f32,
    animate: bool,
    /// The terminal shows 24-bit color.
    rgb: bool,
    busy: bool,
    failed: bool,
    status: Vec<String>,
    quit: bool,
}

/// Something Enter does, and whether the keyboard already has it.
struct Action {
    button: String,
    done: bool,
    /// Starts with ✓ if `done`, otherwise with ●.
    note: String,
}

enum Mood {
    Fine,
    Busy,
    Failed,
}

/// The tallest rows, from 3 lines down to 1, for which everything fits.
fn tallest(room: Rect, build: impl Fn(u16) -> Vec<Line<'static>>) -> Vec<Line<'static>> {
    let fits = |lines: &Vec<Line>| {
        lines.len() <= room.height as usize
            && lines.iter().all(|line| line.width() <= room.width as usize)
    };
    (2..=3)
        .rev()
        .map(&build)
        .find(fits)
        .unwrap_or_else(|| build(1))
}

impl App {
    fn new(dry_run: bool) -> Self {
        Self {
            dry_run,
            screen: 0,
            pane: Pane::Main,
            clock: 0.0,
            time: 0.0,
            animate: true,
            rgb: true,
            effect: EFFECTS.iter().position(|e| e.name == "solid").unwrap_or(0),
            setting: 0,
            color: [0xff, 0x88, 0x00],
            multicolor: false,
            speed: 50,
            brightness: 100,
            zone: ZoneArg::Keys,
            typing: None,
            selected_profile: 0,
            active_profile: None,
            rows: Vec::new(),
            on_keyboard: None,
            travel_row: 0,
            point: Travel::DEFAULT,
            rapid_on: false,
            rapid: RapidTrigger::default(),
            actuated: [None; 3],
            busy: false,
            failed: false,
            status: Vec::new(),
            quit: false,
        }
    }

    fn effect(&self) -> &'static Effect {
        &EFFECTS[self.effect]
    }

    /// The color that would be sent; `None` is multicolored.
    fn effective_color(&self) -> Option<[u8; 3]> {
        let effect = self.effect();
        let multicolor = self.multicolor && effect.name != "solid";
        (effect.takes_color && !multicolor).then_some(self.color)
    }

    fn on_update(&mut self, update: Update) {
        self.busy = false;
        self.failed = false;
        self.status = match update {
            Update::Info {
                rows,
                profile,
                lighting,
            } => {
                self.show_lighting(lighting);
                self.rows = rows;
                self.active_profile = profile;
                self.selected_profile = profile.unwrap_or(self.selected_profile);
                Vec::new()
            }
            Update::Profile(n, lighting) => {
                self.show_lighting(lighting);
                self.active_profile = Some(n);
                vec![format!("✓ profile {} is active", n + 1)]
            }
            Update::Lit(n, lighting, zone, now) => {
                self.active_profile = Some(n);
                self.on_keyboard = now;
                let what = describe(&lighting, zone);
                match now {
                    Some(now) if now.has(&lighting, zone) => {
                        vec![format!("✓ {what} is stored in profile {}", n + 1)]
                    }
                    Some(now) => {
                        self.failed = true;
                        vec![
                            format!("sent {what}, but the keyboard reports"),
                            format!("keys: {}; sides: {}", now.keys, now.sides),
                        ]
                    }
                    None => vec![format!("sent {what} to profile {}, not confirmed", n + 1)],
                }
            }
            Update::Actuated(n, point, rapid) => {
                self.active_profile = Some(n);
                self.actuated[n as usize] = Some((point, rapid));
                let what = describe_actuation(point, rapid);
                vec![format!("✓ sent {what}, stored in profile {}", n + 1)]
            }
            Update::Dry(lines) => lines,
            Update::Failed(e) => {
                self.failed = true;
                vec![format!("error: {e}")]
            }
        };
    }

    /// Shows what the keyboard has, but keeps choices that were not applied yet.
    fn show_lighting(&mut self, now: Option<OnKeyboard>) {
        let first = self.rows.is_empty();
        let unchanged = first || self.is_applied();
        self.on_keyboard = now;
        let Some(now) = now.filter(|_| unchanged) else {
            return;
        };
        let Some(keys) = now.keys.lighting() else {
            return;
        };
        self.effect = EFFECTS
            .iter()
            .position(|e| e == keys.effect)
            .unwrap_or(self.effect);
        self.multicolor = keys.color.is_none();
        self.color = keys.color.unwrap_or(self.color);
        self.speed = keys.speed;
        self.brightness = keys.brightness;
        self.zone = ZoneArg::Keys;
    }

    /// Whether the keyboard already has the lighting on screen.
    fn is_applied(&self) -> bool {
        self.on_keyboard
            .zip(self.lighting().ok())
            .is_some_and(|(now, lighting)| now.has(&lighting, self.zone))
    }

    /// Returns what to ask the keyboard, if anything. Only Enter changes the keyboard.
    fn on_key(&mut self, key: KeyEvent) -> Option<Request> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = key.code == KeyCode::Char('c');
            return None;
        }
        if self.typing.is_some() {
            self.type_color(key.code);
            return None;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('a') => self.animate = !self.animate,
            KeyCode::Char('r') if !self.busy => return Some(Request::Refresh),
            KeyCode::Char(c @ '1'..='4') => {
                self.screen = c as usize - '1' as usize;
                self.pane = Pane::Main;
            }
            KeyCode::Tab => self.next_pane(1),
            KeyCode::BackTab => self.next_pane(self.panes().len() - 1),
            code => match (self.pane, self.screen) {
                (Pane::Tabs, _) => self.on_tabs_key(code),
                (_, 0) => return self.on_lighting_key(code),
                (_, 1) => return self.on_profile_key(code),
                (_, 2) => return self.on_actuation_key(code),
                _ if matches!(code, KeyCode::Up | KeyCode::Esc) => self.pane = Pane::Tabs,
                _ => {}
            },
        }
        None
    }

    fn panes(&self) -> &'static [Pane] {
        match self.screen {
            0 => &[Pane::Tabs, Pane::Main, Pane::Settings],
            _ => &[Pane::Tabs, Pane::Main],
        }
    }

    fn next_pane(&mut self, by: usize) {
        let panes = self.panes();
        let now = panes.iter().position(|p| *p == self.pane).unwrap_or(0);
        self.pane = panes[(now + by) % panes.len()];
    }

    fn on_tabs_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Left => self.screen = self.screen.saturating_sub(1),
            KeyCode::Right => self.screen = (self.screen + 1).min(SCREENS.len() - 1),
            KeyCode::Down | KeyCode::Enter => self.pane = Pane::Main,
            _ => {}
        }
    }

    fn on_profile_key(&mut self, code: KeyCode) -> Option<Request> {
        match code {
            KeyCode::Up if self.selected_profile == 0 => self.pane = Pane::Tabs,
            KeyCode::Up => self.selected_profile -= 1,
            KeyCode::Down => self.selected_profile = (self.selected_profile + 1).min(2),
            KeyCode::Esc => self.pane = Pane::Tabs,
            KeyCode::Enter if !self.busy => return Some(Request::Profile(self.selected_profile)),
            _ => {}
        }
        None
    }

    fn on_actuation_key(&mut self, code: KeyCode) -> Option<Request> {
        match code {
            KeyCode::Up if self.travel_row == 0 => self.pane = Pane::Tabs,
            KeyCode::Up => self.travel_row -= 1,
            KeyCode::Down => self.travel_row = (self.travel_row + 1).min(TRAVEL_ROWS.len() - 1),
            KeyCode::Esc => self.pane = Pane::Tabs,
            KeyCode::Left | KeyCode::Right => {
                let up = code == KeyCode::Right;
                match self.travel_row {
                    0 => self.point = self.point.step(up),
                    1 => self.rapid_on = !self.rapid_on,
                    2 if self.rapid_on => self.rapid.press = self.rapid.press.step(up),
                    3 if self.rapid_on => self.rapid.release = self.rapid.release.step(up),
                    _ => {}
                }
            }
            KeyCode::Enter if !self.busy => {
                let (point, rapid) = self.actuation();
                return Some(Request::Actuation(point, rapid));
            }
            _ => {}
        }
        None
    }

    /// What Enter would send.
    fn actuation(&self) -> (Travel, Option<RapidTrigger>) {
        (self.point, self.rapid_on.then_some(self.rapid))
    }

    fn on_lighting_key(&mut self, code: KeyCode) -> Option<Request> {
        let in_settings = self.pane == Pane::Settings;
        let (row, last) = if in_settings {
            (&mut self.setting, SETTINGS.len() - 1)
        } else {
            (&mut self.effect, EFFECTS.len() - 1)
        };
        match code {
            KeyCode::Up if *row == 0 => self.pane = Pane::Tabs,
            KeyCode::Up => *row -= 1,
            KeyCode::Down => *row = (*row + 1).min(last),
            KeyCode::Esc if in_settings => self.pane = Pane::Main,
            KeyCode::Esc => self.pane = Pane::Tabs,
            KeyCode::Left if in_settings => self.adjust(false),
            KeyCode::Right if in_settings => self.adjust(true),
            KeyCode::Right => self.pane = Pane::Settings,
            KeyCode::Char('c') if self.effect().takes_color => {
                self.pane = Pane::Settings;
                self.setting = 0;
                self.typing = Some(String::new());
            }
            KeyCode::Enter if !self.busy => match self.lighting() {
                Ok(lighting) => return Some(Request::Light(lighting, self.zone)),
                Err(e) => self.on_update(Update::Failed(e)),
            },
            _ => {}
        }
        None
    }

    /// What Enter would send.
    fn lighting(&self) -> Result<Lighting, String> {
        Lighting::new(
            self.effect().name,
            self.effective_color(),
            self.speed,
            self.brightness,
        )
    }

    fn adjust(&mut self, up: bool) {
        let step = |v: u8| {
            if up {
                (v + STEP).min(100)
            } else {
                v.saturating_sub(STEP)
            }
        };
        match SETTINGS[self.setting] {
            Setting::Speed => self.speed = step(self.speed),
            Setting::Brightness => self.brightness = step(self.brightness),
            Setting::Zone => {
                self.zone = match (self.zone, up) {
                    (ZoneArg::All, true) | (ZoneArg::Sides, false) => ZoneArg::Keys,
                    (ZoneArg::Keys, true) | (ZoneArg::All, false) => ZoneArg::Sides,
                    (ZoneArg::Sides, true) | (ZoneArg::Keys, false) => ZoneArg::All,
                }
            }
            Setting::Color => self.next_color(up),
        }
    }

    /// Cycles through the palette, with "multicolored" after the last color.
    fn next_color(&mut self, up: bool) {
        if !self.effect().takes_color {
            return;
        }
        let colors = PALETTE.len();
        let choices = if self.effect().name == "solid" {
            colors
        } else {
            colors + 1
        };
        let current = match self.effective_color() {
            None => Some(colors),
            Some(color) => PALETTE.iter().position(|c| *c == color),
        };
        let next = match (current, up) {
            (Some(i), true) => (i + 1) % choices,
            (Some(i), false) => (i + choices - 1) % choices,
            (None, _) => 0, // a typed color
        };
        self.multicolor = next == colors;
        if let Some(color) = PALETTE.get(next) {
            self.color = *color;
        }
    }

    fn type_color(&mut self, code: KeyCode) {
        let Some(text) = &mut self.typing else { return };
        match code {
            KeyCode::Char(c) if c.is_ascii_hexdigit() && text.len() < 6 => text.push(c),
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Esc => self.typing = None,
            KeyCode::Enter => {
                if let Ok(color) = parse_color(text) {
                    self.color = color;
                    self.multicolor = false;
                    self.typing = None;
                }
            }
            _ => {}
        }
    }

    // What the screens say. The look decides where and how.

    fn profile_text(&self) -> String {
        match self.active_profile {
            Some(n) => format!("profile {}", n + 1),
            None => "profile unknown".into(),
        }
    }

    fn apply(&self, done: bool, what: &str) -> Action {
        Action {
            button: match self.active_profile {
                Some(n) => format!("Enter  Apply to profile {}", n + 1),
                None => "Enter  Apply to the active profile".into(),
            },
            done,
            note: if done {
                format!("✓ the keyboard has this {what}")
            } else {
                format!("● not applied yet, replaces the {what} there now")
            },
        }
    }

    fn apply_lighting(&self) -> Action {
        self.apply(self.is_applied(), "lighting")
    }

    fn apply_actuation(&self) -> Action {
        let sent = self.active_profile.and_then(|n| self.actuated[n as usize]);
        self.apply(sent == Some(self.actuation()), "actuation")
    }

    fn switch_profile(&self) -> Action {
        let chosen = self.selected_profile;
        Action {
            button: format!("Enter  Switch to profile {}", chosen + 1),
            done: self.active_profile == Some(chosen),
            note: match self.active_profile {
                Some(n) if n == chosen => "✓ this profile is active".into(),
                Some(n) => format!("● profile {} is active now", n + 1),
                None => "● the active profile is not known".into(),
            },
        }
    }

    /// The color setting in words, if it is not one color.
    fn color_text(&self) -> String {
        match (&self.typing, self.effective_color()) {
            (Some(text), _) => format!("#{text}_"),
            (_, Some(color)) => hex_color(color),
            _ if self.effect().takes_color => "multicolored".into(),
            _ => "chosen by the effect".into(),
        }
    }

    fn status_title(&self) -> (String, Mood) {
        if self.busy {
            let spinner = SPINNER[(self.clock * 8.0) as usize % SPINNER.len()];
            (format!("{spinner} TALKING TO THE KEYBOARD"), Mood::Busy)
        } else if self.failed {
            ("PROBLEM".into(), Mood::Failed)
        } else {
            ("STATUS".into(), Mood::Fine)
        }
    }

    fn preview(&self) -> Preview<'static> {
        Preview {
            effect: self.effect().name,
            color: self.effective_color(),
            speed: self.speed,
            brightness: self.brightness,
            zone: self.zone,
            time: self.time,
        }
    }

    /// The tallest settings that leave room for the preview, but a large preview comes first.
    fn fit_preview(
        &self,
        room: Rect,
        build: impl Fn(u16) -> Vec<Line<'static>>,
    ) -> (Vec<Line<'static>>, Option<Scale>) {
        [(3, true), (2, true), (2, false), (1, false)]
            .into_iter()
            // Other terminals would show the wrong colors.
            .filter(|_| self.rgb)
            .find_map(|(height, large)| {
                let lines = build(height);
                let scale = SCALES.into_iter().find(|s| {
                    s.is_large() == large
                        && s.width() < room.width
                        && s.height() as usize + lines.len() <= room.height as usize
                })?;
                Some((lines, Some(scale)))
            })
            .unwrap_or_else(|| (tallest(room, build), None))
    }

    /// Where the user is.
    fn place(&self) -> String {
        let screen = SCREENS[self.screen];
        match (self.pane, self.screen) {
            (Pane::Tabs, _) => format!("Screens › {screen}"),
            (Pane::Settings, _) => format!("{screen} › {}", SETTINGS[self.setting].name()),
            (Pane::Main, 0) => format!("{screen} › {}", self.effect().name),
            (Pane::Main, 1) => format!("{screen} › Profile {}", self.selected_profile + 1),
            (Pane::Main, 2) => format!("{screen} › {}", TRAVEL_ROWS[self.travel_row].trim()),
            _ => screen.into(),
        }
    }

    /// What the keys do there.
    fn hints(&self) -> &'static [(&'static str, &'static str)] {
        match (self.pane, self.screen) {
            _ if self.typing.is_some() => &[
                ("0-9 a-f", "type color"),
                ("Enter", "ok"),
                ("Esc", "cancel"),
            ],
            (Pane::Tabs, _) => &[
                ("←→", "screen"),
                ("↓", "open"),
                ("a", "animation on/off"),
                ("q", "quit"),
            ],
            (Pane::Settings, _) | (_, 2) => &[
                ("↑↓", "move"),
                ("←→", "change"),
                ("Esc", "back"),
                ("Enter", "apply"),
            ],
            (_, 0) => &[
                ("↑↓", "effect"),
                ("→", "settings"),
                ("Enter", "apply"),
                ("q", "quit"),
            ],
            (_, 1) => &[
                ("↑↓", "choose"),
                ("Enter", "switch"),
                ("Esc", "back"),
                ("q", "quit"),
            ],
            _ => &[("r", "refresh"), ("Esc", "back"), ("q", "quit")],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    const LOOKS: [Look; 2] = [Look::A, Look::B];

    fn press(app: &mut App, codes: &[KeyCode]) -> Option<Request> {
        codes
            .iter()
            .fold(None, |_, code| app.on_key((*code).into()))
    }

    fn screen(look: Look, app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| look.draw(app, f)).unwrap();
        terminal.backend().to_string()
    }

    fn light(name: &str, color: Option<[u8; 3]>, speed: u8) -> Lighting {
        Lighting::new(name, color, speed, 100).unwrap()
    }

    #[test]
    fn only_enter_changes_the_keyboard() {
        use KeyCode::*;
        let mut app = App::new(true);
        for code in [
            Up, Down, Right, Right, Left, Down, Right, Esc, Esc, Right, Down, Up, Up, Tab, BackTab,
        ] {
            assert_eq!(app.on_key(code.into()), None);
        }
        assert_eq!(
            press(&mut app, &[Char('3'), Right, Down, Left, Down, Left]),
            None
        );
        assert_eq!(press(&mut app, &[Char('4'), Enter]), None); // Device screen
        assert_eq!(press(&mut app, &[Char('1'), Up, Esc, Enter]), None); // opens the screen
        assert_eq!(
            press(&mut app, &[Char('2'), Down, Enter]),
            Some(Request::Profile(1))
        );
        app.busy = true;
        assert_eq!(press(&mut app, &[Enter]), None);
        assert_eq!(press(&mut app, &[Char('1'), Enter]), None);
        assert_eq!(press(&mut app, &[Char('3'), Enter]), None);
        assert_eq!(press(&mut app, &[Char('r')]), None);
    }

    #[test]
    fn moves_between_panes() {
        use KeyCode::*;
        let mut app = App::new(true);
        let mut at = |codes: &[KeyCode]| {
            press(&mut app, codes);
            (app.screen, app.pane)
        };
        assert_eq!(at(&[Right]), (0, Pane::Settings));
        assert_eq!(at(&[Esc]), (0, Pane::Main));
        assert_eq!(at(&[Esc]), (0, Pane::Tabs));
        assert_eq!(at(&[Right]), (1, Pane::Tabs));
        assert_eq!(at(&[Down]), (1, Pane::Main));
        assert_eq!(at(&[Up]), (1, Pane::Tabs)); // up from the first row
        assert_eq!(at(&[Left, Tab, Tab]), (0, Pane::Settings));
        assert_eq!(at(&[Tab]), (0, Pane::Tabs));
        assert_eq!(at(&[BackTab]), (0, Pane::Settings));
        assert_eq!(at(&[Char('4')]), (3, Pane::Main)); // has no settings pane
    }

    #[test]
    fn builds_the_chosen_lighting() {
        use KeyCode::*;
        let mut app = App::new(true);
        let orange = Some([0xff, 0x88, 0]);
        let sent = press(&mut app, &[Enter]);
        assert_eq!(
            sent,
            Some(Request::Light(light("solid", orange, 50), ZoneArg::Keys))
        );
        // One effect up is breathing; one row down is speed, two more the zone.
        let sent = press(
            &mut app,
            &[Up, Right, Down, Right, Down, Down, Right, Enter],
        );
        assert_eq!(
            sent,
            Some(Request::Light(
                light("breathing", orange, 55),
                ZoneArg::Sides
            ))
        );
    }

    #[test]
    fn starts_from_what_the_keyboard_has() {
        let stored = |l: &Lighting| Stored::from(l);
        let blue = light("breathing", Some([0, 0, 255]), 30);
        let rainbow = light("rainbow", None, 50);
        let info = |keys, sides| Update::Info {
            rows: vec![("model", "x".into())],
            profile: Some(1),
            lighting: Some(OnKeyboard {
                keys: stored(keys),
                sides: stored(sides),
            }),
        };
        let mut app = App::new(false);
        app.on_update(info(&blue, &rainbow));
        assert_eq!(
            (app.lighting().unwrap(), app.zone),
            (blue.clone(), ZoneArg::Keys)
        );
        assert!(app.is_applied());

        // Follows the keyboard to another profile, unless something was changed on screen.
        let on = |l: &Lighting| {
            Some(OnKeyboard {
                keys: stored(l),
                sides: stored(l),
            })
        };
        app.on_update(Update::Profile(2, on(&rainbow)));
        assert_eq!(
            (app.lighting().unwrap(), app.zone),
            (rainbow.clone(), ZoneArg::Keys)
        );
        press(&mut app, &[KeyCode::Right, KeyCode::Down, KeyCode::Right]);
        let edited = app.lighting().unwrap();
        assert!(!app.is_applied());
        app.on_update(Update::Profile(1, on(&blue)));
        assert_eq!(app.lighting().unwrap(), edited);

        // The keyboard has the last word.
        app.on_update(Update::Lit(1, edited, ZoneArg::All, on(&blue)));
        assert!(app.failed && !app.is_applied());
        let edited = app.lighting().unwrap();
        app.on_update(Update::Lit(1, edited, ZoneArg::All, None));
        assert!(!app.failed && app.status[0].contains("not confirmed"));
    }

    #[test]
    fn builds_the_chosen_actuation() {
        use KeyCode::*;
        let mm = |s| actuation::parse_travel(s).unwrap();
        let mut app = App::new(true);
        // Press and release do nothing while rapid trigger is off.
        let sent = press(&mut app, &[Char('3'), Left, Down, Down, Right, Enter]);
        assert_eq!(sent, Some(Request::Actuation(mm("1.9"), None)));
        let sent = press(&mut app, &[Up, Right, Down, Right, Down, Right, Enter]);
        let rapid = actuation::parse_rapid_trigger("0.3,0.4").unwrap();
        assert_eq!(sent, Some(Request::Actuation(mm("1.9"), Some(rapid))));

        app.on_update(Update::Actuated(2, mm("1.9"), Some(rapid)));
        for look in LOOKS {
            assert_shows(look, &app, &["the keyboard has this", "profile 3"]);
        }
        press(&mut app, &[Left]);
        for look in LOOKS {
            assert_shows(look, &app, &["not applied yet"]);
        }
    }

    #[test]
    fn every_effect_can_be_applied() {
        for multicolor in [false, true] {
            for effect in 0..EFFECTS.len() {
                let mut app = App {
                    effect,
                    multicolor,
                    ..App::new(true)
                };
                assert!(press(&mut app, &[KeyCode::Enter]).is_some());
            }
        }
    }

    #[test]
    fn types_and_cycles_colors() {
        use KeyCode::*;
        let mut app = App::new(true);
        press(
            &mut app,
            &[Char('c'), Char('3'), Char('q'), Char('0'), Enter],
        );
        assert_eq!(app.typing.as_deref(), Some("30")); // not finished, and q is not a digit
        press(
            &mut app,
            &[Char('6'), Char('0'), Char('F'), Char('f'), Enter],
        );
        assert_eq!(
            (app.typing.clone(), app.color, app.quit),
            (None, [0x30, 0x60, 0xff], false)
        );
        app.effect = EFFECTS.iter().position(|e| e.name == "breathing").unwrap();
        let start = app.effective_color();
        let seen: Vec<_> = (0..PALETTE.len() + 1)
            .map(|_| {
                app.adjust(true);
                app.effective_color()
            })
            .collect();
        assert!(seen.contains(&None));
        assert_eq!(seen.last(), Some(&start));
    }

    fn assert_shows(look: Look, app: &App, parts: &[&str]) {
        let text = screen(look, app, 80, 24);
        for part in parts {
            assert!(text.contains(part), "{look:?}: {part} missing in\n{text}");
        }
        println!("{text}");
    }

    #[test]
    fn draws_every_screen_at_any_size() {
        for look in LOOKS {
            for rgb in [true, false] {
                let mut app = App::new(true);
                app.rgb = rgb;
                app.on_update(dry(&Request::Refresh));
                for number in 0..SCREENS.len() {
                    app.screen = number;
                    for pane in [Pane::Tabs, Pane::Main, Pane::Settings] {
                        app.pane = pane;
                        for (w, h) in [
                            (1, 1),
                            (20, 5),
                            (47, 12),
                            (80, 24),
                            (100, 32),
                            (114, 40),
                            (140, 45),
                            (200, 60),
                        ] {
                            screen(look, &app, w, h);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shows_what_matters_in_a_small_terminal() {
        use KeyCode::*;
        for look in LOOKS {
            let mut app = App::new(true);
            app.on_update(dry(&Request::Refresh));
            let parts = [
                "▶ solid",
                "ff8800",
                "dry run",
                "not applied yet",
                "Lighting › solid",
            ];
            assert_shows(look, &app, &parts);
            press(&mut app, &[Char('3')]);
            let parts = [
                "▶ REGISTERS AT",
                "2.0 mm",
                "Enter  Apply",
                "cannot read the current",
            ];
            assert_shows(look, &app, &parts);
            press(&mut app, &[Char('1')]);

            app.dry_run = false; // leaves more room
            app.zone = ZoneArg::All;
            let lighting = app.lighting().unwrap();
            let stored = Stored::from(&lighting);
            let now = OnKeyboard {
                keys: stored,
                sides: stored,
            };
            app.on_update(Update::Lit(1, lighting, app.zone, Some(now)));
            assert_shows(look, &app, &["side lights follow the keys", "keys + sides"]);
            app.zone = ZoneArg::Keys;
            press(&mut app, &[Right]);
            let parts = [
                "▶ COLOR",
                "profile 2",
                "the keyboard has this",
                "Lighting › Color",
                "▇▇ ▇▇", // the preview
            ];
            assert_shows(look, &app, &parts);
            press(&mut app, &[Char('2')]);
            let parts = ["▶", "PROFILE 1", "PROFILE 2", "● active", "Switch to"];
            assert_shows(look, &app, &parts);
        }
    }
}
