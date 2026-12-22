//! The terminal app. The keyboard needs about half a second per command, so a worker thread
//! talks to it while this one keeps drawing.
use crate::{
    describe_actuation, describe_device, hex, info_queries, open_keyboard,
    preview::{self, Preview},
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
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, List, ListItem, ListState, Paragraph, Tabs, Wrap},
    Frame,
};
use std::{
    sync::mpsc::{channel, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

/// Where the user is: a filled bar in this style, and borders in its color.
const ACCENT: Color = Color::Cyan;
const HERE: Style = Style::new()
    .fg(Color::Black)
    .bg(ACCENT)
    .add_modifier(Modifier::BOLD);
const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
const TICK: Duration = Duration::from_millis(50);
const STEP: u8 = 5;
const SCREENS: [&str; 4] = ["Lighting", "Profiles", "Actuation", "Device"];
const TRAVEL_ROWS: [&str; 4] = ["Registers at", "Rapid trigger", "  Press", "  Release"];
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

pub fn run(dry_run: bool, allow_untested: bool) -> Result<(), String> {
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
    let result = event_loop(&mut terminal, &mut app, &requests, &updates);
    ratatui::restore();
    // Let a command that is under way finish, so the keyboard is not left half changed.
    drop(requests);
    worker.join().map_err(|_| "the keyboard thread crashed")?;
    result
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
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
        terminal.draw(|frame| app.draw(frame)).map_err(io)?;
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

/// A row with a value that ←→ change, highlighted if the user is on it.
fn setting_line(label: &str, value: Vec<Span<'static>>, here: bool) -> Line<'static> {
    let (marker, style) = if here {
        ("▶", HERE)
    } else {
        (" ", Style::new())
    };
    let arrow = |a: &'static str| {
        if here {
            a.fg(ACCENT).bold()
        } else {
            " ".repeat(a.chars().count()).into()
        }
    };
    let mut line = Line::from(vec![
        Span::styled(format!("{marker} {label:<13}"), style),
        arrow(" ◀ "),
    ]);
    line.extend(value);
    line.push_span(arrow(" ▶"));
    line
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

    /// A box that stands out when the user is in it.
    fn pane_block(&self, title: &str, pane: Pane) -> Block<'static> {
        if self.pane == pane {
            Block::bordered()
                .border_type(BorderType::Thick)
                .border_style(ACCENT)
                .title(Span::styled(format!(" {title} "), HERE))
        } else {
            Block::bordered()
                .border_style(Color::DarkGray)
                .title(format!(" {title} "))
        }
    }

    /// Lets a rainbow flow around the box the user is in.
    fn paint_border(&self, frame: &mut Frame, area: Rect, pane: Pane) {
        if self.pane != pane || !self.rgb {
            return;
        }
        let area = area.intersection(frame.area());
        let buf = frame.buffer_mut();
        for at in area.positions() {
            let cell = &mut buf[at];
            if matches!(cell.symbol(), "━" | "┃" | "┏" | "┓" | "┗" | "┛") {
                // Rows are about twice as tall as columns are wide.
                let along = (at.x - area.x) + 2 * (at.y - area.y);
                cell.set_fg(preview::rainbow(along as f32 / 60.0, self.time));
            }
        }
    }

    fn logo(&self) -> Line<'static> {
        let letters = " gimmictl ".chars().zip(0u8..).map(|(c, i)| {
            let color = if self.rgb {
                preview::rainbow(i as f32 / 10.0, self.time)
            } else {
                ACCENT
            };
            Span::styled(c.to_string(), Style::new().fg(color).bold())
        });
        Line::from_iter(letters)
    }

    /// Selected rows keep a marker when the user is elsewhere, but lose the bar.
    fn row_style(&self, pane: Pane) -> Style {
        if self.pane == pane {
            HERE
        } else {
            Style::new().bold()
        }
    }

    fn draw(&self, frame: &mut Frame) {
        let [tabs, body, status, keys] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(6),
            // A dry run lists every report here.
            Constraint::Length(if self.dry_run { 8 } else { 4 }),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        let profile = match self.active_profile {
            Some(n) => format!(" profile {} ", n + 1),
            None => " profile unknown ".into(),
        };
        let mut block = Block::bordered().border_style(Color::DarkGray);
        if self.pane == Pane::Tabs {
            block = block.border_type(BorderType::Thick).border_style(ACCENT);
        }
        block = block.title(self.logo());
        if self.dry_run {
            block = block.title(" dry run, nothing is sent ".yellow());
        }
        let tab_style = if self.pane == Pane::Tabs {
            HERE
        } else {
            Style::new().fg(ACCENT).bold().underlined()
        };
        frame.render_widget(
            Tabs::new(
                SCREENS
                    .iter()
                    .zip(1..)
                    .map(|(name, n)| format!(" {n} {name} ")),
            )
            .select(self.screen)
            .highlight_style(tab_style)
            .divider("")
            .block(block.title_top(Line::from(profile).bold().right_aligned())),
            tabs,
        );
        self.paint_border(frame, tabs, Pane::Tabs);
        match self.screen {
            0 => self.draw_lighting(frame, body),
            1 => self.draw_profiles(frame, body),
            2 => self.draw_actuation(frame, body),
            _ => self.draw_device(frame, body),
        }

        let (title, style) = if self.busy {
            let spinner = SPINNER[(self.clock * 8.0) as usize % SPINNER.len()];
            (
                format!(" {spinner} Talking to the keyboard "),
                Color::Yellow,
            )
        } else if self.failed {
            (" Problem ".into(), Color::Red)
        } else {
            (" Status ".into(), Color::Green)
        };
        let border = if self.busy || self.failed {
            style
        } else {
            Color::DarkGray
        };
        frame.render_widget(
            Paragraph::new(self.status.join("\n"))
                .style(style)
                .wrap(Wrap { trim: true })
                .block(Block::bordered().border_style(border).title(title)),
            status,
        );
        frame.render_widget(self.footer(), keys);
    }

    /// Where the user is, then what the keys do there.
    fn footer(&self) -> Line<'static> {
        let mut place = vec![SCREENS[self.screen].to_string()];
        match (self.pane, self.screen) {
            (Pane::Tabs, _) => place.insert(0, "Screens".into()),
            (Pane::Settings, _) => place.push(SETTINGS[self.setting].name().into()),
            (Pane::Main, 0) => place.push(self.effect().name.into()),
            (Pane::Main, 1) => place.push(format!("Profile {}", self.selected_profile + 1)),
            (Pane::Main, 2) => place.push(TRAVEL_ROWS[self.travel_row].trim().into()),
            _ => {}
        }
        let keys: &[(&str, &str)] = match (self.pane, self.screen) {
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
        };
        let mut line = Line::from(Span::styled(format!(" {} ", place.join(" › ")), HERE));
        for (key, what) in keys {
            line.push_span("  ");
            line.push_span(key.fg(ACCENT).bold());
            line.push_span(format!(" {what}"));
        }
        line
    }

    fn draw_lighting(&self, frame: &mut Frame, area: Rect) {
        let [left, right] =
            Layout::horizontal([Constraint::Length(24), Constraint::Min(30)]).areas(area);
        let mut state = ListState::default().with_selected(Some(self.effect));
        frame.render_stateful_widget(
            List::new(EFFECTS.iter().map(|e| e.name))
                .highlight_symbol("▶ ")
                .highlight_style(self.row_style(Pane::Main))
                .block(self.pane_block("Effect", Pane::Main)),
            left,
            &mut state,
        );
        self.paint_border(frame, left, Pane::Main);

        let bar = |percent: u8| {
            let filled = percent as usize / 5;
            format!(
                "{}{} {percent:>3}%",
                "█".repeat(filled),
                "░".repeat(20 - filled)
            )
            .into()
        };
        let mut lines: Vec<Line> = SETTINGS
            .iter()
            .enumerate()
            .map(|(i, setting)| {
                let value: Vec<Span> = match setting {
                    Setting::Color => self.color_spans(),
                    Setting::Speed => vec![bar(self.speed)],
                    Setting::Brightness => vec![bar(self.brightness)],
                    Setting::Zone => vec![zone_name(self.zone).into()],
                };
                let here = self.pane == Pane::Settings && i == self.setting;
                setting_line(setting.name(), value, here)
            })
            .collect();

        if self.zone != ZoneArg::Keys {
            lines.push(
                "  On the 75% ISO, side lights follow the keys instead."
                    .dim()
                    .into(),
            );
        }
        lines.extend(self.apply_lines(self.is_applied(), "lighting"));
        let mut block = self.pane_block("Settings", Pane::Settings);
        let inner = block.inner(right);
        let effect = self.effect();
        let room = self.rgb
            && inner.width > preview::WIDTH
            && inner.height as usize > lines.len() + preview::HEIGHT as usize;
        if room {
            block = block.title_bottom(preview::caption(effect.name));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(block),
            right,
        );
        self.paint_border(frame, right, Pane::Settings);
        if room {
            let area = Rect::new(
                inner.x + 1,
                inner.bottom() - preview::HEIGHT,
                preview::WIDTH,
                preview::HEIGHT,
            );
            Preview {
                effect: effect.name,
                color: self.effective_color(),
                speed: self.speed,
                brightness: self.brightness,
                zone: self.zone,
                time: self.time,
            }
            .draw(area, frame.buffer_mut());
        }
    }

    /// The Apply button, and whether the keyboard already has these values.
    fn apply_lines(&self, sent: bool, what: &str) -> [Line<'static>; 3] {
        let button = match self.active_profile {
            Some(n) => format!(" Enter  Apply to profile {} ", n + 1),
            None => " Enter  Apply to the active profile ".into(),
        };
        let (style, note) = if sent {
            (
                Style::new().dim(),
                format!("✓ the keyboard has this {what}").green(),
            )
        } else {
            (
                Style::new().fg(Color::Black).bg(Color::Green).bold(),
                format!("● not applied yet, replaces the {what} there now").yellow(),
            )
        };
        [
            Line::default(),
            Line::from(vec!["  ".into(), Span::styled(button, style)]),
            Line::from(vec!["  ".into(), note]),
        ]
    }

    fn draw_actuation(&self, frame: &mut Frame, area: Rect) {
        let bar = |travel: Travel| -> Span {
            let filled = travel.tenths() as usize / 2; // 20 blocks are 4 mm, the full travel
            format!("{}{} {travel}", "█".repeat(filled), "░".repeat(20 - filled)).into()
        };
        let mut lines: Vec<Line> = TRAVEL_ROWS
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let value = match i {
                    0 => bar(self.point),
                    1 if self.rapid_on => "on".green().bold(),
                    1 => "off".into(),
                    _ if !self.rapid_on => "turn on rapid trigger first".dim(),
                    2 => bar(self.rapid.press),
                    _ => bar(self.rapid.release),
                };
                let here = self.pane == Pane::Main && i == self.travel_row;
                setting_line(label, vec![value], here)
            })
            .collect();
        let sent = self.active_profile.and_then(|n| self.actuated[n as usize]);
        lines.extend(self.apply_lines(sent == Some(self.actuation()), "actuation"));
        lines.push(Line::default());
        lines.extend(
            [
                "  Lower registers sooner, higher needs a deeper press.",
                "  Rapid trigger releases and presses again on small movements.",
                "  Applies to all keys. Shows defaults: gimmictl cannot read the current values.",
            ]
            .map(|text| Line::from(text).dim()),
        );
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(self.pane_block("Actuation", Pane::Main)),
            area,
        );
        self.paint_border(frame, area, Pane::Main);
    }

    fn color_spans(&self) -> Vec<Span<'static>> {
        if let Some(text) = &self.typing {
            return vec![format!("#{text}_").yellow()];
        }
        match self.effective_color() {
            Some(color) => {
                let [r, g, b] = color;
                vec!["██ ".fg(Color::Rgb(r, g, b)), hex_color(color).into()]
            }
            None if self.effect().takes_color => vec!["multicolored".into()],
            None => vec!["chosen by the effect".into()],
        }
    }

    fn draw_profiles(&self, frame: &mut Frame, area: Rect) {
        let items = (0..3u8).map(|n| {
            let active = if self.active_profile == Some(n) {
                "  ● active"
            } else {
                ""
            };
            ListItem::new(format!("Profile {}{active}", n + 1))
        });
        let mut state = ListState::default().with_selected(Some(self.selected_profile as usize));
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("▶ ")
                .highlight_style(self.row_style(Pane::Main))
                .block(self.pane_block("Profiles", Pane::Main)),
            area,
            &mut state,
        );
        self.paint_border(frame, area, Pane::Main);
    }

    fn draw_device(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = self
            .rows
            .iter()
            .map(|(label, value)| format!("{label:<17}{value}").into())
            .collect();
        if lines.is_empty() {
            lines.push("Nothing read from a keyboard yet.".into());
        }
        lines.extend([
            Line::default(),
            Line::from(
                "Polling rate and sleep timer: see `gimmictl help polling` and `help sleep`.",
            )
            .dim(),
        ]);
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(self.pane_block("Device", Pane::Main)),
            area,
        );
        self.paint_border(frame, area, Pane::Main);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn press(app: &mut App, codes: &[KeyCode]) -> Option<Request> {
        codes
            .iter()
            .fold(None, |_, code| app.on_key((*code).into()))
    }

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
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
        let text = screen(&app, 80, 24);
        assert!(
            text.contains("the keyboard has this") && text.contains("profile 3"),
            "{text}"
        );
        press(&mut app, &[Left]);
        let text = screen(&app, 80, 24);
        assert!(text.contains("not applied yet"), "{text}");
        println!("{text}");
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

    #[test]
    fn draws_every_screen_at_any_size() {
        let mut app = App::new(true);
        app.on_update(dry(&Request::Refresh));
        for number in 0..SCREENS.len() {
            app.screen = number;
            for (w, h) in [(1, 1), (20, 5), (80, 24), (200, 60)] {
                screen(&app, w, h);
            }
        }
        app.screen = 0;
        let text = screen(&app, 80, 24);
        for part in [
            "▶ solid",
            "ff8800",
            "dry run",
            "not applied yet",
            "Lighting › solid",
        ] {
            assert!(text.contains(part), "{part} missing in\n{text}");
        }
        app.dry_run = false; // leaves more room
        let lighting = app.lighting().unwrap();
        let stored = Stored::from(&lighting);
        let now = OnKeyboard {
            keys: stored,
            sides: stored,
        };
        app.on_update(Update::Lit(1, lighting, app.zone, Some(now)));
        press(&mut app, &[KeyCode::Right]);
        let text = screen(&app, 80, 24);
        for part in [
            "▶ Color",
            "profile 2",
            "the keyboard has this",
            "Lighting › Color",
        ] {
            assert!(text.contains(part), "{part} missing in\n{text}");
        }
        assert!(text.contains("▇▇ ▇▇"), "no preview in\n{text}");
        println!("{text}");
    }
}
