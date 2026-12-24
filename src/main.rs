mod preview;
mod tui;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use gimmictl::{
    actuation::{self, parse_rapid_trigger, parse_travel, Actuation, RapidTrigger, Travel},
    device::{self, Found, Keyboard},
    examine,
    lighting::{self, parse_color, Lighting, Stored, Zone, EFFECTS},
    models::{self, MODELS},
    protocol as p, saved,
};
use std::{
    fs,
    io::{stdin, stdout, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const HELP: &str = "\
Examples:
  gimmictl                                         Open the terminal app
  gimmictl info                                    What is connected, and its firmware
  gimmictl examine                                 Describe any GMMK, sending nothing
  gimmictl light --color ff8800                    Solid orange
  gimmictl light breathing --color 3060ff          Pulsing blue
  gimmictl light rainbow --zone keys               Rainbow, leaving the side setting alone
  gimmictl save my-lights.txt                      Keep the lighting of this profile
  gimmictl restore my-lights.txt                   Put it back
  gimmictl profile 2                               Switch to profile 2
  gimmictl actuation 1.5                           Keys register at 1.5 mm
  gimmictl actuation 1.5 --rapid-trigger 0.3       The same, with rapid trigger
  gimmictl --dry-run light --color ff8800          Show the bytes, send nothing

Run `gimmictl help <command>` for the options of one command.
Not affiliated with or endorsed by Glorious.";

/// Unofficial Linux command-line tool for GMMK keyboards
#[derive(Parser)]
#[command(version, after_help = HELP)]
struct Cli {
    /// Print what would be sent, without looking for or opening a keyboard
    #[arg(long, global = true)]
    dry_run: bool,
    /// Also print the bytes exchanged with the keyboard
    #[arg(long, short, global = true)]
    verbose: bool,
    /// Change settings on a model nobody has tested yet
    #[arg(long, global = true)]
    allow_untested: bool,
    /// Leave the mouse to the terminal in the terminal app, for example to select text
    #[arg(long)]
    no_mouse: bool,
    /// Without a command, the terminal app opens
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Show the model, firmware versions and settings the keyboard can report
    Info,
    /// Read stored settings as raw bytes; changes nothing (experimental)
    Dump,
    /// Describe any connected GMMK keyboard, also unsupported ones; sends nothing to it
    Examine,
    /// List supported models
    Models,
    /// List lighting effects
    Effects,
    /// Switch to a profile
    Profile {
        #[arg(value_parser = clap::value_parser!(u8).range(1..=3))]
        number: u8,
    },
    /// Show the polling rate, or set it in Hz (needs RF firmware 200 or later)
    Polling {
        #[arg(value_parser = ["8000", "4000", "2000", "1000", "500", "250", "125"])]
        hz: Option<String>,
    },
    /// Set when the lights go to sleep: minutes, or "never" (wired models only)
    Sleep {
        #[arg(value_parser = parse_minutes)]
        minutes: Minutes,
    },
    /// Set how far keys go down before they register, for all keys in the active profile
    Actuation {
        /// Millimetres, 0.2 to 3.7
        #[arg(value_parser = parse_travel)]
        point: Travel,
        /// Release and press again on small movements: millimetres, or press,release
        #[arg(long, value_name = "MM", value_parser = parse_rapid_trigger)]
        rapid_trigger: Option<RapidTrigger>,
    },
    /// Save the lighting of the active profile to a new file (not colors painted on single keys)
    Save { file: PathBuf },
    /// Put saved lighting into the active profile
    Restore { file: PathBuf },
    /// Set the lighting of the active profile
    Light {
        /// Effect name, see `gimmictl effects`
        #[arg(default_value = "solid")]
        effect: String,
        /// Color such as ff8800; without it, effects are multicolored
        #[arg(long, value_parser = parse_color)]
        color: Option<[u8; 3]>,
        /// Animation speed in percent
        #[arg(long, default_value_t = 50)]
        speed: u8,
        /// Brightness in percent
        #[arg(long, default_value_t = 100)]
        brightness: u8,
        /// Which lights to change; on the 75% ISO, side lights follow the keys whatever is set
        #[arg(long, value_enum, default_value = "all")]
        zone: ZoneArg,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum ZoneArg {
    All,
    Keys,
    Sides,
}

impl ZoneArg {
    fn zones(self) -> &'static [Zone] {
        match self {
            Self::All => &[Zone::Keys, Zone::Sides],
            Self::Keys => &[Zone::Keys],
            Self::Sides => &[Zone::Sides],
        }
    }
}

fn zone_label(zone: Zone) -> &'static str {
    match zone {
        Zone::Keys => "key lighting",
        Zone::Sides => "side lighting",
    }
}

#[derive(Clone, Copy)]
struct Minutes(Option<u16>);

fn parse_minutes(s: &str) -> Result<Minutes, String> {
    let minutes = match s {
        "never" => None,
        _ => Some(s.parse().map_err(|_| "expected minutes or never")?),
    };
    p::set_sleep(minutes).map(|_| Minutes(minutes))
}

fn main() -> ExitCode {
    // Rust ignores SIGPIPE, which turns `gimmictl examine | head` into a panic. End quietly instead.
    // SAFETY: nothing else has run yet, and the default action is always valid.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let Some(command) = &cli.command else {
        if stdin().is_terminal() && stdout().is_terminal() {
            return tui::run(cli.dry_run, cli.allow_untested, !cli.no_mouse);
        }
        Cli::command().print_help().map_err(|e| e.to_string())?;
        return Err("the terminal app needs a terminal; pass a command instead".into());
    };
    match command {
        Command::Models => {
            for m in &MODELS {
                let ids = m.ids.map(|id| {
                    format!(
                        "{:04x}:{:04x}{}",
                        id.0,
                        id.1,
                        if models::is_tested(id) { "*" } else { "" }
                    )
                });
                println!("{:<34}{}", m.name, ids.join("  "));
            }
            println!("\n* tested; the others are read-only unless you pass --allow-untested");
            Ok(())
        }
        Command::Effects => {
            for e in &EFFECTS {
                println!(
                    "{:<20}{}",
                    e.name,
                    if e.takes_color { "--color" } else { "" }
                );
            }
            Ok(())
        }
        Command::Info => info(&cli),
        Command::Dump => dump(&cli),
        Command::Examine => examine(&cli),
        Command::Save { file } => save(&cli, file),
        Command::Restore { file } => restore(&cli, file),
        Command::Profile { number } => profile(&cli, number - 1),
        Command::Polling { hz } => {
            let hz = hz.as_ref().map(|hz| hz.parse()).transpose();
            polling(&cli, hz.map_err(|_| "invalid polling rate")?)
        }
        Command::Actuation {
            point,
            rapid_trigger,
        } => set_actuation(&cli, *point, *rapid_trigger),
        Command::Sleep { minutes } => set_sleep(&cli, minutes.0),
        Command::Light {
            effect,
            color,
            speed,
            brightness,
            zone,
        } => {
            let lighting = Lighting::new(effect, *color, *speed, *brightness)?;
            light(&cli, &lighting, *zone)
        }
    }
}

/// Refuses to open an untested model for writing unless that was asked for.
fn open_keyboard(allow_untested: bool, writes: bool) -> Result<(Found, Keyboard), String> {
    let found = device::find()?;
    if writes && !allow_untested && !models::is_tested(found.id) {
        return Err(format!(
            "nobody has tested changing settings on the {} ({:04x}:{:04x}) yet; \
             pass --allow-untested to try it",
            found.model.name, found.id.0, found.id.1
        ));
    }
    let keyboard = found.open()?;
    Ok((found, keyboard))
}

/// The keyboard, or a stand-in that prints the bytes instead.
enum Link {
    Dry,
    Real {
        found: Found,
        keyboard: Keyboard,
        verbose: bool,
    },
}

impl Link {
    fn open(cli: &Cli, writes: bool) -> Result<Self, String> {
        if cli.dry_run {
            return Ok(Self::Dry);
        }
        let (found, keyboard) = open_keyboard(cli.allow_untested, writes)?;
        Ok(Self::Real {
            found,
            keyboard,
            verbose: cli.verbose,
        })
    }

    fn send(&self, label: &str, report: &p::Report) -> Result<(), String> {
        match self {
            Self::Dry => {
                show(label, report);
                Ok(())
            }
            Self::Real {
                keyboard, verbose, ..
            } => {
                if *verbose {
                    eprintln!("> {label}: {}", hex(report));
                }
                keyboard.send(report)
            }
        }
    }

    /// `None` in a dry run.
    fn query(&self, label: &str, report: &p::Report) -> Result<Option<p::Report>, String> {
        match self {
            Self::Dry => {
                show(label, report);
                Ok(None)
            }
            Self::Real {
                keyboard, verbose, ..
            } => {
                if *verbose {
                    eprintln!("> {label}: {}", hex(report));
                }
                let reply = keyboard.query(report)?;
                if *verbose {
                    eprintln!("< {label}: {}", hex(&reply));
                }
                Ok(Some(reply))
            }
        }
    }
}

/// All 65 bytes on the wire, with the zeros at the end counted instead of printed.
fn hex(report: &p::Report) -> String {
    let wire = device::to_wire(report);
    let used = wire.iter().rposition(|b| *b != 0).map_or(1, |i| i + 1);
    let hex: Vec<String> = wire[..used].iter().map(|b| format!("{b:02x}")).collect();
    format!("{} (then {} zero bytes)", hex.join(" "), wire.len() - used)
}

fn show(label: &str, report: &p::Report) {
    println!("would send {label}: {}", hex(report));
}

fn describe_polling(hz: Option<u16>) -> String {
    hz.map_or("not reported by this firmware".into(), |hz| {
        format!("{hz} Hz")
    })
}

fn describe_sleep(seconds: Option<u16>) -> String {
    match seconds {
        None => "never".into(),
        Some(s) if s % 60 == 0 => format!("{} min", s / 60),
        Some(s) => format!("{s} s"),
    }
}

/// The row that the terminal app can change.
const POLLING_RATE: &str = "polling rate";

type Show = fn(&p::Report) -> String;

/// What the keyboard can report about itself, and how to read each reply.
fn info_queries() -> [(&'static str, p::Report, Show); 9] {
    [
        (
            "main firmware",
            p::get_firmware(p::FW_KEYBOARD),
            p::parse_firmware,
        ),
        ("RF firmware", p::get_firmware(p::FW_RF), p::parse_firmware),
        (
            "LED firmware",
            p::get_firmware(p::FW_LED),
            p::parse_firmware,
        ),
        ("active profile", p::get_profile(), |r| {
            p::parse_profile(r).map_or_else(|e| e, |n| (n + 1).to_string())
        }),
        (POLLING_RATE, p::get_polling(), |r| {
            describe_polling(p::parse_polling(r))
        }),
        ("sleep timer", p::get_sleep(), |r| {
            describe_sleep(p::parse_sleep(r))
        }),
        (
            "actuation mode",
            actuation::get_mode(),
            actuation::parse_mode,
        ),
        ("key lighting", lighting::get_stored(Zone::Keys), |r| {
            Stored::from_reply(Zone::Keys, r).map_or_else(|e| e, |s| s.to_string())
        }),
        ("side lighting", lighting::get_stored(Zone::Sides), |r| {
            Stored::from_reply(Zone::Sides, r).map_or_else(|e| e, |s| s.to_string())
        }),
    ]
}

fn describe_device(found: &Found) -> [(&'static str, String); 2] {
    let tested = if models::is_tested(found.id) {
        ""
    } else {
        ", untested"
    };
    [
        (
            "model",
            format!(
                "{} ({:04x}:{:04x}{tested})",
                found.model.name, found.id.0, found.id.1
            ),
        ),
        (
            "connection",
            format!("{}, USB port {}", found.node.display(), found.port()),
        ),
    ]
}

fn info(cli: &Cli) -> Result<(), String> {
    let link = Link::open(cli, false)?;
    if let Link::Real { found, .. } = &link {
        for (label, value) in describe_device(found) {
            println!("{:<17}{value}", format!("{label}:"));
        }
    }
    // One part not answering must not hide the rest: the LED firmware was seen to go quiet
    // after a polling change until the keyboard was replugged.
    let mut answers = 0;
    let (mut active, mut mode) = (None, None);
    for (label, request, show) in &info_queries() {
        match link.query(label, request) {
            Ok(None) => answers += 1,
            Ok(Some(reply)) => {
                answers += 1;
                println!("{:<17}{}", format!("{label}:"), show(&reply));
                if *request == p::get_profile() {
                    active = Some(reply);
                } else if *request == actuation::get_mode() {
                    mode = Some(reply);
                }
            }
            Err(e) => println!("{:<17}no answer ({e})", format!("{label}:")),
        }
    }
    if answers == 0 {
        return Err("the keyboard did not answer".into());
    }
    if let Link::Real { found, .. } = &link {
        let last = last_actuation(found, active.as_ref(), mode.as_ref());
        println!("{:<17}{}", format!("{LAST_ACTUATION}:"), last.text);
    }
    Ok(())
}

fn examine(cli: &Cli) -> Result<(), String> {
    if cli.dry_run {
        println!(
            "examine sends nothing; it would only read {}",
            examine::USB_DEVICES
        );
        return Ok(());
    }
    let devices = examine::scan(Path::new(examine::USB_DEVICES))
        .map_err(|e| format!("cannot read {}: {e}", examine::USB_DEVICES))?;
    if devices.is_empty() {
        return Err("no GMMK keyboard found on USB; is it connected with a cable?".into());
    }
    println!("gimmictl {}, nothing was sent\n", env!("CARGO_PKG_VERSION"));
    for device in &devices {
        println!("{device}");
    }
    Ok(())
}

fn dump(cli: &Cli) -> Result<(), String> {
    let link = Link::open(cli, false)?;
    let active = ("active profile (85)".to_string(), p::get_profile());
    for (label, request) in std::iter::once(active).chain(p::experimental_queries()) {
        match &link {
            Link::Dry => show(&label, &request),
            // The key tables come back without a command byte, so show whatever was answered.
            Link::Real { keyboard, .. } => match keyboard.query_unchecked(&request) {
                Ok(reply) => {
                    println!("{label}");
                    for row in reply.chunks(16) {
                        let bytes: Vec<_> = row.iter().map(|b| format!("{b:02x}")).collect();
                        println!("  {}", bytes.join(" "));
                    }
                }
                Err(e) => println!("{label}\n  no answer ({e})"),
            },
        }
    }
    Ok(())
}

fn profile(cli: &Cli, profile: u8) -> Result<(), String> {
    let link = Link::open(cli, true)?;
    link.send("profile change", &p::set_profile(profile)?)?;
    if let Some(reply) = link.query("active profile query", &p::get_profile())? {
        let active = p::parse_profile(&reply)?;
        if active != profile {
            return Err(format!("the keyboard stayed on profile {}", active + 1));
        }
        println!("profile {} is active", profile + 1);
    }
    Ok(())
}

fn set_sleep(cli: &Cli, minutes: Option<u16>) -> Result<(), String> {
    let link = Link::open(cli, true)?;
    if let Link::Real { found, .. } = &link {
        if found.model.wireless {
            return Err("sleep is not supported on wireless models yet: \
                        it would turn off their battery-saving timers"
                .into());
        }
    }
    link.send("sleep timer", &p::set_sleep(minutes)?)?;
    if let Some(reply) = link.query("sleep timer query", &p::get_sleep())? {
        let actual = p::parse_sleep(&reply);
        if actual != minutes.map(|m| m * 60) {
            return Err(format!(
                "the keyboard did not store the timer, it still reports {}; \
                 its firmware may be too old to support this",
                describe_sleep(actual)
            ));
        }
        println!("sleep timer: {}", describe_sleep(actual));
    }
    Ok(())
}

fn light(cli: &Cli, lighting: &Lighting, zone: ZoneArg) -> Result<(), String> {
    let stored = Stored::from(lighting);
    send_lighting(cli, zone.zones().iter().map(|z| (*z, stored)).collect())
}

/// Sends the lighting, then asks the keyboard what it has.
fn send_lighting(cli: &Cli, wanted: Vec<(Zone, Stored)>) -> Result<(), String> {
    let link = Link::open(cli, true)?;
    for (zone, stored) in &wanted {
        link.send(zone_label(*zone), &stored.report(*zone))?;
    }
    for (zone, wanted) in wanted {
        let label = zone_label(zone);
        let Some(reply) = link.query(label, &lighting::get_stored(zone))? else {
            continue;
        };
        match Stored::from_reply(zone, &reply) {
            Ok(now) if now.matches(&wanted) => println!("{label}: {now}"),
            Ok(now) => println!("{label}: sent {wanted}, but the keyboard reports {now}"),
            Err(e) => println!("{label}: sent {wanted}, not confirmed ({e})"),
        }
    }
    Ok(())
}

fn save(cli: &Cli, path: &Path) -> Result<(), String> {
    let link = Link::open(cli, false)?;
    let read = |zone| {
        link.query(zone_label(zone), &lighting::get_stored(zone))?
            .map(|reply| Stored::from_reply(zone, &reply))
            .transpose()
    };
    let (Some(keys), Some(sides)) = (read(Zone::Keys)?, read(Zone::Sides)?) else {
        return Ok(()); // dry run
    };
    // Never overwrites: the file may be the only copy of someone's lighting.
    fs::File::create_new(path)
        .and_then(|mut f| f.write_all(lighting::to_file(&keys, &sides).as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "saved to {}\n  keys:  {keys}\n  sides: {sides}",
        path.display()
    );
    Ok(())
}

fn restore(cli: &Cli, path: &Path) -> Result<(), String> {
    let error = |e: String| format!("{}: {e}", path.display());
    let text = fs::read_to_string(path).map_err(|e| error(e.to_string()))?;
    let (keys, sides) = lighting::from_file(&text).map_err(error)?;
    send_lighting(cli, vec![(Zone::Keys, keys), (Zone::Sides, sides)])
}

fn describe_actuation(point: Travel, rapid: Option<RapidTrigger>) -> String {
    let rapid = rapid.map_or("off".into(), |r| {
        format!("{} press, {} release", r.press, r.release)
    });
    format!("actuation {point}, rapid trigger {rapid}")
}

const LAST_ACTUATION: &str = "last actuation";

/// The actuation gimmictl last sent to the active profile.
struct LastActuation {
    /// `None` if it is unknown or not in use.
    value: Option<Actuation>,
    text: String,
}

/// Takes the replies about the active profile and the actuation mode, if there were any.
fn last_actuation(
    found: &Found,
    active: Option<&p::Report>,
    mode: Option<&p::Report>,
) -> LastActuation {
    let last = active
        .ok_or("the active profile is unknown".into())
        .and_then(p::parse_profile_and_layer)
        .and_then(|active| saved::load(&saved::path()?, found.id, active));
    let preset = mode.is_some_and(actuation::uses_preset);
    let text = match last {
        Ok(Some((point, rapid))) => format!(
            "{} (set by gimmictl{})",
            describe_actuation(point, rapid).trim_start_matches("actuation "),
            if preset { ", not in use now" } else { "" }
        ),
        Ok(None) => "unknown, nothing remembered for this profile".into(),
        Err(ref e) => format!("unknown ({e})"),
    };
    LastActuation {
        value: last.ok().flatten().filter(|_| !preset),
        text,
    }
}

/// Remembers what was sent, or forgets the old value if sending failed halfway. Returns a warning
/// if that did not work, as the keyboard itself was changed.
fn remember_actuation(
    found: &Found,
    active: (u8, u8),
    value: Actuation,
    sent: Result<(), String>,
) -> Result<Option<String>, String> {
    let value = sent.is_ok().then_some(value);
    let stored = saved::path().and_then(|path| saved::store(&path, found.id, active, value));
    sent?;
    Ok(stored
        .err()
        .map(|e| format!("could not remember this: {e}")))
}

fn set_actuation(cli: &Cli, point: Travel, rapid: Option<RapidTrigger>) -> Result<(), String> {
    let link = Link::open(cli, true)?;
    let active = match link.query("active profile query", &p::get_profile())? {
        Some(reply) => p::parse_profile_and_layer(&reply)?,
        None => {
            println!("(assuming the keyboard answers profile 1, layer 1)");
            (0, 0)
        }
    };
    let report = actuation::set_all_keys(active, point, rapid)?;
    let sent = link
        .send("custom actuation", &actuation::use_custom())
        .and_then(|()| link.send("actuation", &report));
    let Link::Real { found, .. } = &link else {
        return sent;
    };
    let warning = remember_actuation(found, active, (point, rapid), sent)?;
    println!(
        "sent to profile {}, layer {}: {}",
        active.0 + 1,
        active.1 + 1,
        describe_actuation(point, rapid)
    );
    println!("gimmictl cannot read the values back, so press some keys to check.");
    if let Some(warning) = warning {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

fn polling(cli: &Cli, hz: Option<u16>) -> Result<(), String> {
    let link = Link::open(cli, hz.is_some())?;
    if let Some(hz) = hz {
        if let Some(reply) = link.query("RF firmware query", &p::get_firmware(p::FW_RF))? {
            p::check_polling(&reply, hz)?;
        }
        let profile = match link.query("active profile query", &p::get_profile())? {
            Some(reply) => p::parse_profile(&reply)?,
            None => {
                println!("(assuming the keyboard answers profile 1)");
                0
            }
        };
        link.send("polling rate", &p::set_polling(profile, hz)?)?;
    }
    let Some(reply) = link.query("polling rate query", &p::get_polling())? else {
        return Ok(());
    };
    match (hz, p::parse_polling(&reply)) {
        (None, stored) => println!("polling rate: {}", describe_polling(stored)),
        (Some(hz), Some(stored)) if stored == hz => println!("polling rate set to {hz} Hz"),
        (Some(hz), Some(stored)) => {
            return Err(format!(
                "the keyboard reports {stored} Hz instead of {hz} Hz"
            ))
        }
        (Some(hz), None) => println!(
            "sent {hz} Hz, but not confirmed: this firmware does not report its polling rate"
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_examples_are_valid() {
        Cli::command().debug_assert();
        let examples: Vec<_> = HELP
            .lines()
            .filter_map(|l| l.strip_prefix("  gimmictl "))
            .collect();
        assert_eq!(examples.len(), 12);
        for line in examples {
            let command = line.split("  ").next().unwrap();
            let cli = Cli::try_parse_from(format!("gimmictl {command}").split_whitespace())
                .unwrap_or_else(|e| panic!("{command}: {e}"));
            if let Some(Command::Light {
                effect,
                color,
                speed,
                brightness,
                ..
            }) = cli.command
            {
                Lighting::new(&effect, color, speed, brightness).unwrap();
            }
        }
    }
}
