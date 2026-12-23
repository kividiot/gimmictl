//! The terminal app. The keyboard needs about half a second per command, so a worker thread
//! talks to it while this one keeps drawing. What it looks like is in `draw`.
mod draw;

use crate::{
    describe_actuation, describe_device, hex, info_queries, last_actuation, open_keyboard,
    preview::{Preview, Scale, SCALES},
    remember_actuation, zone_label, ZoneArg, LAST_ACTUATION, POLLING_RATE,
};
use gimmictl::{
    actuation::{self, Actuation, RapidTrigger, Travel},
    device::Keyboard,
    lighting::{self, parse_color, Effect, Lighting, Stored, Zone, EFFECTS},
    protocol as p,
};
use ratatui::{
    crossterm::event::{
        self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Position, Rect},
    text::Line,
};
use std::{
    cell::{Cell, RefCell},
    io::{stdout, Write},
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
const DRY_RUN_NOTE: &str = "dry run, nothing is sent";
const NO_DEVICE_NOTE: &str = "Nothing read from a keyboard yet.";
const DEVICE_NOTE: &str = "For the sleep timer, see `gimmictl help sleep`.";
const POLLING_LOCKED: &str = "locked: needs RF firmware 200 or later";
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
    /// In Hz.
    Polling(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Polling {
    /// Older firmware can stop responding when the rate changes.
    unlocked: bool,
    /// What the keyboard reports, in Hz.
    stored: Option<u16>,
}

type Row = (&'static str, String);

enum Update {
    Info {
        rows: Vec<Row>,
        profile: Option<u8>,
        lighting: Option<OnKeyboard>,
        actuation: Option<Actuation>,
        polling: Polling,
    },
    /// The profile, 0-based, its lighting, and the actuation last sent to it.
    Profile(u8, Option<OnKeyboard>, Option<Actuation>),
    /// The profile the lighting was stored in, what was sent, and what the keyboard has now.
    Lit(u8, Lighting, ZoneArg, Option<OnKeyboard>),
    /// The profile, what was sent, and a warning if it could not be remembered.
    Actuated(u8, Actuation, Option<String>),
    /// The polling rate that was sent, and what the keyboard has now.
    Polled(u16, Option<u16>),
    /// What a dry run would have sent.
    Dry(Vec<String>),
    Failed(String),
}

pub fn run(dry_run: bool, allow_untested: bool, mouse: bool) -> Result<(), String> {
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
    let mouse = mouse.then(MouseReports::start);
    let result = event_loop(&mut terminal, &mut app, &requests, &updates);
    drop(mouse);
    ratatui::restore();
    // Let a command that is under way finish, so the keyboard is not left half changed.
    drop(requests);
    worker.join().map_err(|_| "the keyboard thread crashed")?;
    result
}

/// Makes the terminal report clicks, drags and the wheel, until dropped. Crossterm would also ask
/// for every movement, which wakes the app up for nothing.
struct MouseReports;

impl MouseReports {
    fn start() -> Self {
        Self::write("\x1b[?1000h\x1b[?1002h\x1b[?1006h");
        Self
    }

    fn write(codes: &str) {
        let mut out = stdout();
        // Without the mouse, the app still works.
        let _ = out.write_all(codes.as_bytes()).and_then(|()| out.flush());
    }
}

impl Drop for MouseReports {
    fn drop(&mut self) {
        Self::write("\x1b[?1006l\x1b[?1002l\x1b[?1000l");
    }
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
        terminal.draw(|frame| draw::draw(app, frame)).map_err(io)?;
        let mut wait = TICK;
        while event::poll(wait).map_err(io)? {
            let request = match event::read().map_err(io)? {
                Event::Key(key) if key.kind != KeyEventKind::Release => app.on_key(key),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                _ => None,
            };
            if let Some(request) = request {
                submit(app, request)?;
            }
            // Dragging sends many events, which need no drawing in between. Anything else does,
            // as the next click is about what is on screen by then.
            if app.dragging.is_none() {
                break;
            }
            wait = Duration::ZERO;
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
    let active = || keyboard.query(&p::get_profile());
    match request {
        Request::Refresh => {
            let mut rows = Vec::from(describe_device(&found));
            let mut profile = None;
            let mut answers = 0;
            let (mut keys, mut sides) = (None, None);
            let (mut active, mut mode) = (None, None);
            let mut polling = Polling::default();
            for (label, query, show) in &info_queries() {
                rows.push((
                    label,
                    match keyboard.query(query) {
                        Ok(reply) => {
                            answers += 1;
                            if *query == p::get_profile() {
                                profile = p::parse_profile(&reply).ok();
                                active = Some(reply);
                            } else if *query == p::get_firmware(p::FW_RF) {
                                polling.unlocked = p::can_set_polling(&reply);
                            } else if *query == p::get_polling() {
                                polling.stored = p::parse_polling(&reply);
                            } else if *query == actuation::get_mode() {
                                mode = Some(reply);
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
            let last = last_actuation(&found, active.as_ref(), mode.as_ref());
            rows.push((LAST_ACTUATION, last.text));
            let lighting = keys
                .zip(sides)
                .map(|(keys, sides)| OnKeyboard { keys, sides });
            Ok(Update::Info {
                rows,
                profile,
                lighting,
                actuation: last.value,
                polling,
            })
        }
        Request::Profile(wanted) => {
            keyboard.send(&p::set_profile(*wanted)?)?;
            let reply = active()?;
            let now = p::parse_profile(&reply)?;
            if now != *wanted {
                return Err(format!("the keyboard stayed on profile {}", now + 1));
            }
            let mode = keyboard.query(&actuation::get_mode()).ok();
            let last = last_actuation(&found, Some(&reply), mode.as_ref());
            Ok(Update::Profile(
                now,
                OnKeyboard::read(&keyboard)?,
                last.value,
            ))
        }
        Request::Light(lighting, zone) => {
            // Ask first: the profile can also be switched on the keyboard itself.
            let profile = p::parse_profile(&active()?)?;
            for zone in zone.zones() {
                keyboard.send(&lighting.report(*zone))?;
            }
            let now = OnKeyboard::read(&keyboard)?;
            Ok(Update::Lit(profile, lighting.clone(), *zone, now))
        }
        Request::Actuation(point, rapid) => {
            let active = p::parse_profile_and_layer(&active()?)?;
            let report = actuation::set_all_keys(active, *point, *rapid)?;
            let sent = keyboard
                .send(&actuation::use_custom())
                .and_then(|()| keyboard.send(&report));
            let value = (*point, *rapid);
            let warning = remember_actuation(&found, active, value, sent)?;
            Ok(Update::Actuated(active.0, value, warning))
        }
        Request::Polling(hz) => {
            // Ask again: another keyboard may be connected by now.
            if !p::can_set_polling(&keyboard.query(&p::get_firmware(p::FW_RF))?) {
                return Err(format!("the polling rate is {POLLING_LOCKED}"));
            }
            let profile = p::parse_profile(&active()?)?;
            keyboard.send(&p::set_polling(profile, *hz)?)?;
            let reply = keyboard.query(&p::get_polling()).map_err(|e| {
                format!("no answer after changing the polling rate, try replugging: {e}")
            })?;
            Ok(Update::Polled(*hz, p::parse_polling(&reply)))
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
        Request::Polling(hz) => match p::set_polling(0, *hz) {
            Ok(report) => vec![
                line("RF firmware query", &p::get_firmware(p::FW_RF)),
                query,
                line(POLLING_RATE, &report),
                line("polling rate query", &p::get_polling()),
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

/// What a click can hit.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Tab(usize),
    Effect(usize),
    /// A row with a value.
    Row(usize, ValueArea),
    Profile(u8),
    /// Apply or Switch.
    Button,
    Refresh,
}

/// Where the value of a row starts, and how long its gauge is, or 0 without one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ValueArea {
    start: u16,
    gauge: u16,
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
    /// On the button below the rows. Enter does the same on any row.
    on_button: bool,
    /// Index into `TRAVEL_ROWS`.
    travel_row: usize,
    point: Travel,
    rapid_on: bool,
    rapid: RapidTrigger,
    /// Actuation last sent by gimmictl, per profile. It cannot be read back.
    actuated: [Option<Actuation>; 3],
    polling: Polling,
    /// Index into `p::RATES`, which starts with the fastest.
    rate: usize,
    /// What was drawn where, for the mouse.
    targets: RefCell<Vec<(Rect, Target)>>,
    /// The first effect on screen, so that the list does not jump when one is clicked.
    first_effect: Cell<usize>,
    /// The gauge that follows the mouse until the button is released.
    dragging: Option<(usize, ValueArea)>,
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
            targets: RefCell::default(),
            first_effect: Cell::new(0),
            dragging: None,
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
            on_button: false,
            travel_row: 0,
            point: Travel::DEFAULT,
            rapid_on: false,
            rapid: RapidTrigger::default(),
            actuated: [None; 3],
            // A dry run changes nothing, so it can show everything.
            polling: Polling {
                unlocked: dry_run,
                stored: None,
            },
            rate: 0,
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
                actuation,
                polling,
            } => {
                self.show_lighting(lighting);
                self.show_actuation(profile, actuation);
                self.show_polling(polling);
                self.rows = rows;
                self.active_profile = profile;
                self.selected_profile = profile.unwrap_or(self.selected_profile);
                Vec::new()
            }
            Update::Profile(n, lighting, actuation) => {
                self.show_lighting(lighting);
                self.show_actuation(Some(n), actuation);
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
            Update::Actuated(n, (point, rapid), warning) => {
                self.active_profile = Some(n);
                self.actuated[n as usize] = Some((point, rapid));
                let what = describe_actuation(point, rapid);
                std::iter::once(format!("✓ sent {what} to profile {}", n + 1))
                    .chain(warning)
                    .collect()
            }
            Update::Polled(hz, now) => {
                self.polling.stored = now;
                match now {
                    Some(now) if now == hz => vec![format!("✓ the polling rate is {hz} Hz")],
                    Some(now) => {
                        self.failed = true;
                        vec![format!("sent {hz} Hz, but the keyboard reports {now} Hz")]
                    }
                    None => vec![format!("sent {hz} Hz, not confirmed")],
                }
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

    /// Starts from what gimmictl last sent, but keeps choices that were not applied yet.
    fn show_actuation(&mut self, profile: Option<u8>, last: Option<Actuation>) {
        let default = (Travel::DEFAULT, None);
        let unchanged = self.actuation() == self.last_actuation().unwrap_or(default);
        if let Some(n) = profile {
            self.actuated[n as usize] = last;
        }
        if unchanged {
            let (point, rapid) = last.unwrap_or(default);
            self.point = point;
            self.rapid_on = rapid.is_some();
            self.rapid = rapid.unwrap_or_default();
        }
    }

    /// Shows what the keyboard has, but keeps a choice that was not applied yet.
    fn show_polling(&mut self, now: Polling) {
        let unchanged = self.rows.is_empty() || self.polling.stored == Some(self.hz());
        self.polling = now;
        let stored = p::RATES.iter().position(|r| Some(r.0) == now.stored);
        if let Some(rate) = stored.filter(|_| unchanged || !now.unlocked) {
            self.rate = rate;
        }
        if self.screen == 3 && !now.unlocked {
            self.on_button = false;
        }
    }

    /// The chosen polling rate.
    fn hz(&self) -> u16 {
        p::RATES[self.rate].0
    }

    /// What gimmictl last sent to the active profile, if known.
    fn last_actuation(&self) -> Option<Actuation> {
        self.active_profile.and_then(|n| self.actuated[n as usize])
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
        if self.on_button {
            match key.code {
                KeyCode::Left | KeyCode::Right | KeyCode::Down => return None,
                KeyCode::Enter => {}
                // Up goes to the last row, and all others work as they do there.
                code => {
                    self.on_button = false;
                    if code == KeyCode::Up {
                        return None;
                    }
                }
            }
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
                _ => return self.on_device_key(code),
            },
        }
        None
    }

    /// Like `on_key`. Only a click on Apply or Switch changes the keyboard.
    fn on_mouse(&mut self, mouse: MouseEvent) -> Option<Request> {
        let target = self.target_at(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragging = None;
                // Do not go on with half a color.
                if self.typing.take().is_none() {
                    return self.on_click(target?, mouse.column);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some((row, area)) = self.dragging {
                    self.set_gauge(row, area, mouse.column);
                }
            }
            MouseEventKind::Up(_) => self.dragging = None,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self.typing.is_none() && matches!(target, Some(Target::Effect(_))) =>
            {
                self.pane = Pane::Main;
                self.on_button = false;
                self.effect = if mouse.kind == MouseEventKind::ScrollUp {
                    self.effect.saturating_sub(1)
                } else {
                    (self.effect + 1).min(EFFECTS.len() - 1)
                };
            }
            _ => {}
        }
        None
    }

    fn target_at(&self, x: u16, y: u16) -> Option<Target> {
        let targets = self.targets.borrow();
        let hit = targets
            .iter()
            .find(|(area, _)| area.contains(Position { x, y }));
        hit.map(|(_, target)| *target)
    }

    fn on_click(&mut self, target: Target, x: u16) -> Option<Request> {
        let was_on_button = std::mem::take(&mut self.on_button);
        let row_pane = if self.screen == 0 {
            Pane::Settings
        } else {
            Pane::Main
        };
        match target {
            Target::Tab(screen) => {
                self.screen = screen;
                self.pane = Pane::Main;
            }
            Target::Effect(effect) => {
                self.effect = effect;
                self.pane = Pane::Main;
            }
            Target::Profile(n) => {
                self.selected_profile = n;
                self.pane = Pane::Main;
            }
            Target::Refresh if !self.busy => return Some(Request::Refresh),
            Target::Refresh => {}
            Target::Button => {
                self.pane = row_pane;
                self.on_button = true;
                return self.on_key(KeyCode::Enter.into());
            }
            Target::Row(row, area) => {
                let before = match self.screen {
                    0 => std::mem::replace(&mut self.setting, row),
                    2 => std::mem::replace(&mut self.travel_row, row),
                    _ => row, // the only one
                };
                let was_here = before == row && self.pane == row_pane && !was_on_button;
                self.pane = row_pane;
                let end = area.start + area.gauge;
                if (area.start..end).contains(&x) {
                    self.dragging = Some((row, area));
                    self.set_gauge(row, area, x);
                } else if was_here && (area.start.saturating_sub(3)..area.start).contains(&x) {
                    self.change(false); // the arrow before the value
                } else if was_here && (end..end + 20).contains(&x) {
                    self.change(true); // the value itself, and the arrow after it
                }
            }
        }
        None
    }

    /// What ←→ do on the row the user is on.
    fn change(&mut self, up: bool) {
        match self.screen {
            0 => self.adjust(up),
            2 => self.adjust_travel(up),
            _ => self.adjust_rate(up),
        }
    }

    /// Fills a gauge up to the mouse.
    fn set_gauge(&mut self, row: usize, area: ValueArea, x: u16) {
        let filled = (x + 1).saturating_sub(area.start).min(area.gauge);
        let part = |of: u16| (filled * of / area.gauge.max(1)) as u8;
        // All gauges go up to 100% or 4 mm.
        let percent = part(100 / STEP as u16) * STEP;
        let travel = Travel::from_tenths(part(40));
        match (self.screen, row) {
            (0, _) if SETTINGS[row] == Setting::Speed => self.speed = percent,
            (0, _) if SETTINGS[row] == Setting::Brightness => self.brightness = percent,
            (2, 0) => self.point = travel,
            (2, 2) => self.rapid.press = travel,
            (2, 3) => self.rapid.release = travel,
            _ => {}
        }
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
            KeyCode::Down if self.selected_profile == 2 => self.on_button = true,
            KeyCode::Down => self.selected_profile += 1,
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
            KeyCode::Down if self.travel_row == TRAVEL_ROWS.len() - 1 => self.on_button = true,
            KeyCode::Down => self.travel_row += 1,
            KeyCode::Esc => self.pane = Pane::Tabs,
            KeyCode::Left | KeyCode::Right => self.adjust_travel(code == KeyCode::Right),
            KeyCode::Enter if !self.busy => {
                let (point, rapid) = self.actuation();
                return Some(Request::Actuation(point, rapid));
            }
            _ => {}
        }
        None
    }

    /// Only the polling rate can be changed here, and only if it is unlocked.
    fn on_device_key(&mut self, code: KeyCode) -> Option<Request> {
        match code {
            KeyCode::Up | KeyCode::Esc => self.pane = Pane::Tabs,
            _ if !self.polling.unlocked => {}
            KeyCode::Down => self.on_button = true,
            KeyCode::Left | KeyCode::Right => self.adjust_rate(code == KeyCode::Right),
            KeyCode::Enter if !self.busy => return Some(Request::Polling(self.hz())),
            _ => {}
        }
        None
    }

    fn adjust_rate(&mut self, up: bool) {
        self.rate = if up {
            self.rate.saturating_sub(1)
        } else {
            (self.rate + 1).min(p::RATES.len() - 1)
        };
    }

    fn adjust_travel(&mut self, up: bool) {
        match self.travel_row {
            0 => self.point = self.point.step(up),
            1 => self.rapid_on = !self.rapid_on,
            2 if self.rapid_on => self.rapid.press = self.rapid.press.step(up),
            3 if self.rapid_on => self.rapid.release = self.rapid.release.step(up),
            _ => {}
        }
    }

    /// What Enter would send.
    fn actuation(&self) -> Actuation {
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
            KeyCode::Down if *row < last => *row += 1,
            KeyCode::Down => self.on_button = in_settings,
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

    // What the screens say. `draw` decides where and how.

    fn profile_text(&self) -> String {
        match self.active_profile {
            Some(n) => format!("profile {}", n + 1),
            None => "profile unknown".into(),
        }
    }

    /// `applied` is what to say if it is `done`.
    fn apply(&self, done: bool, what: &str, applied: &str) -> Action {
        Action {
            button: match self.active_profile {
                Some(n) => format!("Enter  Apply to profile {}", n + 1),
                None => "Enter  Apply to the active profile".into(),
            },
            done,
            note: if done {
                applied.into()
            } else {
                format!("● not applied yet, replaces the {what} there now")
            },
        }
    }

    fn apply_lighting(&self) -> Action {
        self.apply(
            self.is_applied(),
            "lighting",
            "✓ the keyboard has this lighting",
        )
    }

    fn apply_actuation(&self) -> Action {
        let done = self.last_actuation() == Some(self.actuation());
        self.apply(done, "actuation", "✓ last set by gimmictl")
    }

    fn apply_polling(&self) -> Action {
        let done = self.polling.stored == Some(self.hz());
        Action {
            button: format!("Enter  Apply {} Hz", self.hz()),
            done,
            note: if done {
                "✓ the keyboard has this rate".into()
            } else {
                "● not tried on this firmware yet, may need a replug".into()
            },
        }
    }

    /// The first one matters most, in case there is no room for all.
    fn travel_notes(&self) -> [&'static str; 3] {
        [
            if self.last_actuation().is_some() {
                "Applies to all keys. Shows what gimmictl last set; the keyboard cannot tell."
            } else {
                "Applies to all keys. Shows defaults: nothing is remembered for this profile."
            },
            "Lower registers sooner, higher needs a deeper press.",
            "Rapid trigger releases and presses again on small movements.",
        ]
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
            _ if self.on_button => format!("{screen} › {}", self.button_name()),
            (Pane::Settings, _) => format!("{screen} › {}", SETTINGS[self.setting].name()),
            (Pane::Main, 0) => format!("{screen} › {}", self.effect().name),
            (Pane::Main, 1) => format!("{screen} › Profile {}", self.selected_profile + 1),
            (Pane::Main, 2) => format!("{screen} › {}", TRAVEL_ROWS[self.travel_row].trim()),
            _ if self.polling.unlocked => format!("{screen} › Polling rate"),
            _ => screen.into(),
        }
    }

    fn button_name(&self) -> &'static str {
        if self.screen == 1 {
            "Switch"
        } else {
            "Apply"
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
            _ if self.on_button => &[("Enter", "press"), ("↑", "back up"), ("q", "quit")],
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
            _ if self.polling.unlocked => &[
                ("←→", "polling rate"),
                ("Enter", "apply"),
                ("r", "refresh"),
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

    fn press(app: &mut App, codes: &[KeyCode]) -> Option<Request> {
        codes
            .iter()
            .fold(None, |_, code| app.on_key((*code).into()))
    }

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw::draw(app, f)).unwrap();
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
        app.polling.unlocked = false;
        assert_eq!(press(&mut app, &[Char('4'), Enter]), None);
        app.polling.unlocked = true;
        assert_eq!(press(&mut app, &[Left, Right, Left, Down]), None);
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

    fn mouse(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) -> Option<Request> {
        app.on_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    /// Clicks on the first `text` on screen, `right` columns from its start.
    fn click(app: &mut App, size: (u16, u16), text: &str, right: u16) -> Option<Request> {
        let shown = screen(app, size.0, size.1);
        // The backend puts a quote before each line.
        let at = shown.lines().zip(0..).find_map(|(line, y)| {
            let before = line.split_once(text)?.0.chars().count() as u16;
            Some((before - 1 + right, y))
        });
        let at = at.unwrap_or_else(|| panic!("no {text} in\n{shown}"));
        mouse(app, MouseEventKind::Down(MouseButton::Left), at)
    }

    #[test]
    fn only_the_button_changes_the_keyboard_when_clicked() {
        for size in [(80, 24), (140, 45)] {
            let mut app = App::new(true);
            assert_eq!(click(&mut app, size, "breathing", 0), None);
            assert_eq!(app.effect().name, "breathing");
            assert_eq!(click(&mut app, size, "BRIGHTNESS", 0), None);
            assert_eq!(
                (app.pane, app.setting, app.brightness),
                (Pane::Settings, 2, 100)
            );
            let sent = click(&mut app, size, "Enter  Apply", 0);
            assert!(matches!(&sent, Some(Request::Light(l, _)) if l.effect.name == "breathing"));

            assert_eq!(click(&mut app, size, "2 PROFILES", 0), None);
            assert_eq!(click(&mut app, size, "PROFILE 3", 0), None);
            let sent = click(&mut app, size, "Enter  Switch", 0);
            assert_eq!(sent, Some(Request::Profile(2)));

            assert_eq!(click(&mut app, size, "3 ACTUATION", 0), None);
            app.busy = true;
            assert_eq!(click(&mut app, size, "Enter  Apply", 0), None);
            app.busy = false;
            let sent = click(&mut app, size, "Enter  Apply", 0);
            assert!(matches!(sent, Some(Request::Actuation(..))));

            // Everywhere else, every click is harmless.
            for number in 0..SCREENS.len() {
                (app.screen, app.pane) = (number, Pane::Main);
                screen(&app, size.0, size.1);
                for (x, y) in (0..size.1).flat_map(|y| (0..size.0).map(move |x| (x, y))) {
                    (app.screen, app.pane) = (number, Pane::Main);
                    let on = app.target_at(x, y);
                    let sent = mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (x, y));
                    let may_send = matches!(on, Some(Target::Button | Target::Refresh));
                    assert_eq!(sent.is_some(), may_send, "{on:?} at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn gauges_follow_the_mouse() {
        for (size, length) in [((80, 24), 20), ((140, 45), 40)] {
            let mut app = App::new(true);
            // A label starts 3 columns into its row, and the gauge 20.
            click(&mut app, size, "SPEED", 17 + length / 2 - 1);
            assert_eq!(app.speed, 50);
            click(&mut app, size, "SPEED", 17 + length - 1);
            assert_eq!(app.speed, 100);
            // Also outside of it.
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (0, 0));
            assert_eq!(app.speed, 0);
            mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (0, 0));
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (79, 0));
            assert_eq!(app.speed, 0);
            click(&mut app, size, "▶ SPEED", 18 + length + 1); // the value
            assert_eq!(app.speed, STEP);
            click(&mut app, size, "◀", 0);
            assert_eq!(app.speed, 0);

            press(&mut app, &[KeyCode::Char('3')]);
            click(&mut app, size, "REGISTERS AT", 17 + length / 2 - 1);
            assert_eq!(app.point, Travel::DEFAULT);
            // The first click goes to the row, the next one changes it.
            click(&mut app, size, "RAPID TRIGGER", 17);
            assert!(!app.rapid_on);
            click(&mut app, size, "RAPID TRIGGER", 17);
            assert!(app.rapid_on);
            click(&mut app, size, "PRESS", 15);
            assert_eq!(app.rapid.press, actuation::MIN);
        }
    }

    #[test]
    fn polling_is_locked_on_old_firmware() {
        use KeyCode::*;
        let info = |unlocked, hz: u16| Update::Info {
            rows: vec![("model", "x".into()), (POLLING_RATE, format!("{hz} Hz"))],
            profile: Some(0),
            lighting: None,
            actuation: None,
            polling: Polling {
                unlocked,
                stored: Some(hz),
            },
        };
        for size in [(80, 24), (140, 45)] {
            // Not a dry run, so it is locked until the keyboard has answered.
            let mut app = App::new(false);
            let try_all = |app: &mut App| press(app, &[Char('4'), Left, Down, Enter]);
            assert_eq!(try_all(&mut app), None);
            app.on_update(info(false, 8000));
            assert_eq!(try_all(&mut app), None);
            assert_eq!((app.hz(), app.on_button), (8000, false));
            let text = screen(&app, size.0, size.1);
            assert!(
                text.contains(&format!("8000 Hz, {POLLING_LOCKED}")),
                "{text}"
            );
            assert!(!text.contains("Apply"), "{text}");
            assert_eq!(click(&mut app, size, "8000 Hz", 0), None);
            assert_eq!(app.hz(), 8000);

            app.on_update(info(true, 1000));
            assert_eq!(app.hz(), 1000);
            let text = screen(&app, size.0, size.1);
            assert_eq!(text.matches("POLLING RATE").count(), 1, "{text}");
            assert!(!text.contains(POLLING_LOCKED), "{text}");
            click(&mut app, size, "1000 Hz", 0);
            assert_eq!(app.hz(), 2000);
            app.on_update(info(true, 1000)); // a refresh keeps the choice
            let sent = click(&mut app, size, "Enter  Apply", 0);
            assert_eq!(sent, Some(Request::Polling(2000)));
            app.on_update(Update::Polled(2000, Some(1000)));
            assert!(app.failed && !app.apply_polling().done);
            app.on_update(Update::Polled(2000, Some(2000)));
            assert!(!app.failed && app.apply_polling().done);
            app.on_update(info(false, 8000)); // another keyboard
            assert_eq!((app.hz(), app.on_button), (8000, false));
        }
    }

    #[test]
    fn the_effect_list_scrolls_and_stays_put() {
        let mut app = App::new(true);
        screen(&app, 80, 24);
        let list = (3, 8);
        app.effect = 0;
        mouse(&mut app, MouseEventKind::ScrollUp, list);
        assert_eq!(app.effect, 0);
        for _ in 0..30 {
            mouse(&mut app, MouseEventKind::ScrollDown, list);
        }
        assert_eq!(app.effect, EFFECTS.len() - 1);
        screen(&app, 80, 24);
        let clicked = app.target_at(list.0, list.1);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), list);
        screen(&app, 80, 24);
        assert_eq!(app.target_at(list.0, list.1), clicked);
        assert_eq!(clicked, Some(Target::Effect(app.effect)));
    }

    #[test]
    fn the_button_can_be_reached_and_pressed() {
        use KeyCode::*;
        for (screen_key, rows, name) in [
            ('1', 4, "Apply"),
            ('2', 3, "Switch"),
            ('3', 4, "Apply"),
            ('4', 1, "Apply"),
        ] {
            let mut app = App::new(true);
            press(&mut app, &[Char(screen_key)]);
            if screen_key == '1' {
                press(&mut app, &[Right]);
            }
            press(&mut app, &vec![Down; rows - 1]);
            assert!(!app.on_button);
            let from_row = press(&mut app, &[Enter]);
            assert_eq!(press(&mut app, &[Down, Down, Left, Right]), None);
            assert!(app.on_button);
            assert_shows(&app, &["▶ Enter", &format!("› {name}")]);
            assert_eq!(press(&mut app, &[Enter]), from_row);
            assert!(from_row.is_some());

            press(&mut app, &[Up]);
            assert!(!app.on_button);
            assert_eq!(press(&mut app, &[Enter]), from_row); // still on the last row
            let (screen, pane) = (app.screen, app.pane);
            for leave in [Esc, Tab, Char('4')] {
                (app.screen, app.pane) = (screen, pane);
                press(&mut app, &[Down]);
                assert!(app.on_button);
                press(&mut app, &[leave]);
                assert!(!app.on_button);
            }
        }
        // The effect list has no button of its own.
        let mut app = App::new(true);
        press(&mut app, &[Down; 30]);
        assert!(!app.on_button);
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
            actuation: None,
            polling: Polling::default(),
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
        app.on_update(Update::Profile(2, on(&rainbow), None));
        assert_eq!(
            (app.lighting().unwrap(), app.zone),
            (rainbow.clone(), ZoneArg::Keys)
        );
        press(&mut app, &[KeyCode::Right, KeyCode::Down, KeyCode::Right]);
        let edited = app.lighting().unwrap();
        assert!(!app.is_applied());
        app.on_update(Update::Profile(1, on(&blue), None));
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

        app.on_update(Update::Actuated(2, (mm("1.9"), Some(rapid)), None));
        assert_shows(&app, &["last set by gimmictl", "profile 3"]);
        press(&mut app, &[Left]);
        assert_shows(&app, &["not applied yet"]);
    }

    #[test]
    fn starts_from_the_remembered_actuation() {
        use KeyCode::*;
        let mm = |s| actuation::parse_travel(s).unwrap();
        let rapid = actuation::parse_rapid_trigger("0.3,0.4").unwrap();
        let (first, second) = ((mm("1.2"), Some(rapid)), (mm("3.0"), None));
        let default = (Travel::DEFAULT, None);
        let mut app = App::new(false);
        app.on_update(Update::Info {
            rows: vec![("model", "x".into())],
            profile: Some(0),
            lighting: None,
            actuation: Some(first),
            polling: Polling::default(),
        });
        assert_eq!(app.actuation(), first);
        press(&mut app, &[Char('3')]);
        let text = screen(&app, 80, 24);
        assert!(text.contains("last set by gimmictl"), "{text}");

        // Follows the profile, also to one that gimmictl has not set.
        app.on_update(Update::Profile(1, None, None));
        assert_eq!(app.actuation(), default);
        let text = screen(&app, 80, 24);
        assert!(
            text.contains("not applied yet") && text.contains("Shows defaults"),
            "{text}"
        );
        app.on_update(Update::Profile(2, None, Some(second)));
        assert_eq!(app.actuation(), second);

        // Keeps a change that was not applied yet.
        press(&mut app, &[Left]);
        app.on_update(Update::Profile(0, None, Some(first)));
        assert_eq!(app.actuation(), (mm("2.9"), None));

        // A warning does not hide that the keyboard was changed.
        let warning = Some("could not remember this: x".into());
        app.on_update(Update::Actuated(0, second, warning));
        assert!(app.status[0].contains("sent") && app.status[1].contains("could not"));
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

    fn assert_shows(app: &App, parts: &[&str]) {
        let text = screen(app, 80, 24);
        for part in parts {
            assert!(text.contains(part), "{part} missing in\n{text}");
        }
        println!("{text}");
    }

    #[test]
    fn draws_every_screen_at_any_size() {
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
                        screen(&app, w, h);
                    }
                }
            }
        }
    }

    #[test]
    fn shows_what_matters_in_a_small_terminal() {
        use KeyCode::*;
        let mut app = App::new(true);
        app.on_update(dry(&Request::Refresh));
        let parts = [
            "▶ solid",
            "ff8800",
            "dry run",
            "not applied yet",
            "Lighting › solid",
        ];
        assert_shows(&app, &parts);
        press(&mut app, &[Char('3')]);
        let parts = [
            "▶ REGISTERS AT",
            "2.0 mm",
            "Enter  Apply",
            "nothing is remembered",
        ];
        assert_shows(&app, &parts);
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
        assert_shows(&app, &["side lights follow the keys", "keys + sides"]);
        app.zone = ZoneArg::Keys;
        press(&mut app, &[Right]);
        let parts = [
            "▶ COLOR",
            "profile 2",
            "the keyboard has this",
            "Lighting › Color",
            "▇▇ ▇▇", // the preview
        ];
        assert_shows(&app, &parts);
        press(&mut app, &[Char('2')]);
        let parts = ["▶", "PROFILE 1", "PROFILE 2", "● active", "Switch to"];
        assert_shows(&app, &parts);
    }
}
