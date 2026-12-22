//! Look B: a game's heads-up display. What the user is on is written huge at the top, and is a
//! solid bar across its panel below, like in an arcade menu.
use super::*;
use crate::preview;
use ratatui::{
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style, Stylize},
    text::Span,
    widgets::{List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

/// Pane width from which gauges are long, and notes fit next to a button.
const WIDE: u16 = 90;
/// Slashes fill what is empty: the rest of a gauge or of a title bar.
const SLASH: &str = "╱";

/// The few colors of this look: exact ones if the terminal can show them.
struct Theme {
    /// Where the user is.
    here: Color,
    /// Gauges and values.
    value: Color,
    bar: Color,
    go: Color,
}

impl Theme {
    fn new(app: &App) -> Self {
        if app.rgb {
            Self {
                here: Color::Rgb(255, 80, 170),
                value: Color::Rgb(40, 220, 255),
                bar: Color::Rgb(56, 46, 92),
                go: Color::Rgb(255, 214, 60),
            }
        } else {
            Self {
                here: Color::Magenta,
                value: Color::Cyan,
                bar: Color::DarkGray,
                go: Color::Yellow,
            }
        }
    }

    fn here(&self) -> Style {
        Style::new().fg(Color::Black).bg(self.here).bold()
    }

    fn bar(&self) -> Style {
        Style::new().fg(Color::White).bg(self.bar)
    }

    fn go(&self) -> Style {
        Style::new().fg(Color::Black).bg(self.go).bold()
    }
}

/// Five rows of pixels, separated by slashes.
fn glyph(c: char) -> &'static str {
    match c {
        'A' => "###/# #/###/# #/# #",
        'B' => "## /# #/## /# #/## ",
        'C' => "###/#  /#  /#  /###",
        'D' => "## /# #/# #/# #/## ",
        'E' => "###/#  /## /#  /###",
        'F' => "###/#  /## /#  /#  ",
        'G' => "####/#   /# ##/#  #/####",
        'H' => "# #/# #/###/# #/# #",
        'I' => "#/#/#/#/#",
        'J' => "  #/  #/  #/# #/###",
        'K' => "# #/# #/## /# #/# #",
        'L' => "#  /#  /#  /#  /###",
        'M' => "#   #/## ##/# # #/#   #/#   #",
        'N' => "#  #/## #/# ##/#  #/#  #",
        'O' => "###/# #/# #/# #/###",
        'P' => "###/# #/###/#  /#  ",
        'Q' => "### /# # /# # /### /   #",
        'R' => "###/# #/## /# #/# #",
        'S' => "###/#  /###/  #/###",
        'T' => "###/ # / # / # / # ",
        'U' => "# #/# #/# #/# #/###",
        'V' => "# #/# #/# #/# #/ # ",
        'W' => "#   #/#   #/# # #/## ##/#   #",
        'X' => "# #/# #/ # /# #/# #",
        'Y' => "# #/# #/###/ # / # ",
        'Z' => "###/  #/ # /#  /###",
        '0' => "###/# #/# #/# #/###",
        '1' => " # /## / # / # /###",
        '2' => "###/  #/###/#  /###",
        '3' => "###/  #/###/  #/###",
        '4' => "# #/# #/###/  #/  #",
        '5' => "###/#  /###/  #/###",
        '6' => "###/#  /###/# #/###",
        '7' => "###/  #/  #/  #/  #",
        '8' => "###/# #/###/# #/###",
        '9' => "###/# #/###/  #/###",
        '.' => " / / / /#",
        '-' => "  /  /##/  /  ",
        '+' => "   / # /###/ # /   ",
        '#' => " # # /#####/ # # /#####/ # # ",
        '%' => "#  #/  # / #  /#   /#  #",
        '_' => "   /   /   /   /###",
        _ => "  /  /  /  /  ",
    }
}

/// Text in pixels: two columns by one line each if `large`, otherwise one column by half a line.
fn pixels(text: &str, large: bool) -> Vec<String> {
    let rows: Vec<String> = (0..5)
        .map(|row| {
            let parts = text.chars().filter_map(|c| glyph(c).split('/').nth(row));
            parts.collect::<Vec<_>>().join(" ")
        })
        .collect();
    if large {
        let double = |row: &String| row.replace(' ', "  ").replace('#', "██");
        return rows.iter().map(double).collect();
    }
    rows.chunks(2)
        .map(|pair| {
            let below = pair.get(1).map_or("", |row| row.as_str()).chars();
            let both = pair[0].chars().zip(below.chain(std::iter::repeat(' ')));
            both.map(|pixel| match pixel {
                ('#', '#') => '█',
                ('#', _) => '▀',
                (_, '#') => '▄',
                _ => ' ',
            })
            .collect()
        })
        .collect()
}

pub fn draw(app: &App, frame: &mut Frame) {
    let theme = &Theme::new(app);
    let area = frame.area();
    let large = area.width >= 100 && area.height >= 40;
    let hero = match area.height {
        40.. if large => 7,
        30.. => 5,
        20.. => 3,
        _ => 0,
    };
    let [tabs, strip, hero, body, status, keys] = Layout::vertical([
        Constraint::Length(if large { 3 } else { 1 }),
        Constraint::Length(1),
        Constraint::Length(hero),
        Constraint::Min(6),
        // A dry run lists every report here.
        Constraint::Length(if app.dry_run { 8 } else { 3 }),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_tabs(app, theme, frame, tabs);
    draw_strip(app, theme, frame, strip);
    draw_hero(app, theme, frame, hero, large);
    match app.screen {
        0 => draw_lighting(app, theme, frame, body),
        1 => draw_profiles(app, theme, frame, body),
        2 => draw_actuation(app, theme, frame, body),
        _ => draw_device(app, theme, frame, body),
    }
    draw_status(app, theme, frame, status);
    frame.render_widget(footer(app, theme), keys);
}

/// One solid bar with the name, the screens and the profile.
fn draw_tabs(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let mut line = Line::from(" GIMMICTL ".bold());
    if area.width >= 100 {
        line.push_span(SLASH.repeat(3).fg(theme.here));
        line.push_span("  ");
    }
    let mut chosen = (0, 0);
    for (i, name) in SCREENS.iter().enumerate() {
        let (marker, style) = match (i == app.screen, app.pane) {
            (true, Pane::Tabs) => ("▶", theme.here()),
            (true, _) => ("▶", Style::new().fg(theme.here).bold()),
            _ => (" ", Style::new()),
        };
        let text = format!("{marker} {} {} ", i + 1, name.to_uppercase());
        if i == app.screen {
            chosen = (line.width() as u16, text.chars().count() as u16);
        }
        line.push_span(Span::styled(text, style));
    }
    let middle = Rect {
        y: area.y + area.height / 2,
        height: area.height.min(1),
        ..area
    };
    frame.render_widget(Paragraph::new("").style(theme.bar()), area);
    if app.pane == Pane::Tabs {
        // The whole height of the bar.
        let tab = Rect::new(area.x + chosen.0, area.y, chosen.1, area.height);
        let style = theme.here();
        frame.buffer_mut().set_style(tab.intersection(area), style);
    }
    frame.render_widget(Paragraph::new(line), middle);
    let profile = Line::from(format!("{} ", app.profile_text())).bold();
    let width = profile.width() as u16;
    let [_, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(width)]).areas(middle);
    frame.render_widget(Paragraph::new(profile), right);
}

/// A strip of lights, and whether this is a dry run.
fn draw_strip(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let lights = (0..area.width).map(|x| {
        let color = if app.rgb {
            preview::to_color(preview::rainbow(x as f32 / 80.0, app.time, 0.1))
        } else {
            theme.here
        };
        "▀".fg(color)
    });
    frame.render_widget(Line::from_iter(lights), area);
    if app.dry_run {
        frame.render_widget(format!(" {DRY_RUN_NOTE} ").black().on_yellow(), area);
    }
}

/// What the user is on, in a few words.
fn hero_text(app: &App) -> String {
    match (app.pane, app.screen) {
        (Pane::Tabs, _) | (_, 3) => SCREENS[app.screen].into(),
        (Pane::Settings, _) => match SETTINGS[app.setting] {
            Setting::Color if app.typing.is_some() => app.color_text(),
            Setting::Color => match app.effective_color() {
                Some(color) => format!("#{}", hex_color(color)),
                None if app.effect().takes_color => "multicolored".into(),
                None => "by the effect".into(),
            },
            Setting::Speed => format!("{}%", app.speed),
            Setting::Brightness => format!("{}%", app.brightness),
            Setting::Zone => zone_name(app.zone).into(),
        },
        (_, 0) => app.effect().name.into(),
        (_, 1) => format!("profile {}", app.selected_profile + 1),
        _ => match app.travel_row {
            0 => app.point.to_string(),
            2 if app.rapid_on => app.rapid.press.to_string(),
            3 if app.rapid_on => app.rapid.release.to_string(),
            _ if app.rapid_on => "on".into(),
            _ => "off".into(),
        },
    }
}

fn draw_hero(app: &App, theme: &Theme, frame: &mut Frame, area: Rect, large: bool) {
    let text = hero_text(app).to_uppercase();
    let width = area.width.saturating_sub(2) as usize;
    let fits = |rows: &Vec<String>| rows.iter().all(|row| row.chars().count() <= width);
    let rows = Some(pixels(&text, true))
        .filter(|rows| large && fits(rows))
        .unwrap_or_else(|| pixels(&text, false));
    if !fits(&rows) {
        return; // the footer has it too
    }
    let on_color = app.pane == Pane::Settings && SETTINGS[app.setting] == Setting::Color;
    let color = match app.effective_color() {
        Some([r, g, b]) if on_color && app.rgb => Color::Rgb(r, g, b),
        _ => theme.here,
    };
    let height = rows.len() as u16;
    let lines = rows.into_iter().map(|row| {
        let rest = width.saturating_sub(row.chars().count() + 2);
        let slashes = SLASH.repeat(rest).fg(theme.bar);
        // Exact colors are dark enough already.
        let slashes = if app.rgb { slashes } else { slashes.dim() };
        Line::from(vec![" ".into(), row.fg(color), "  ".into(), slashes])
    });
    let middle = Rect {
        y: area.y + area.height.saturating_sub(height) / 2,
        height: height.min(area.height),
        ..area
    };
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), middle);
}

/// Draws the title bar of a panel, solid if the user is in it. Returns the room below.
fn panel(theme: &Theme, frame: &mut Frame, area: Rect, title: &str, here: bool) -> Rect {
    let [top, room] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let (marker, style) = if here {
        ("▶", theme.here())
    } else {
        (" ", theme.bar())
    };
    let text = format!("{marker} {} ", title.trim().to_uppercase());
    let rest = (area.width as usize).saturating_sub(text.chars().count());
    let slashes = if here {
        SLASH.repeat(rest)
    } else {
        String::new()
    };
    frame.render_widget(Paragraph::new(text + &slashes).style(style), top);
    room
}

fn draw_status(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let (title, mood) = app.status_title();
    let room = panel(theme, frame, area, &title, false);
    let color = match mood {
        Mood::Fine => Color::Green,
        Mood::Busy => Color::Yellow,
        Mood::Failed => Color::Red,
    };
    if !matches!(mood, Mood::Fine) {
        let top = Rect { height: 1, ..area }.intersection(area);
        let style = Style::new().fg(Color::Black).bg(color).bold();
        frame.buffer_mut().set_style(top, style);
    }
    let text = app.status.iter().map(|line| Line::from(format!(" {line}")));
    frame.render_widget(
        Paragraph::new(text.collect::<Vec<_>>())
            .style(color)
            .wrap(Wrap { trim: false }),
        room,
    );
}

fn footer(app: &App, theme: &Theme) -> Line<'static> {
    let mut line = Line::from(Span::styled(format!(" {} ", app.place()), theme.here()));
    for (key, what) in app.hints() {
        line.push_span("  ");
        line.push_span(key.fg(theme.value).bold());
        line.push_span(format!(" {what}"));
    }
    line
}

/// The lines above, next to and below a label.
type Value = [Vec<Span<'static>>; 3];

fn plain(value: impl Into<Span<'static>>) -> Value {
    [Vec::new(), vec![value.into()], Vec::new()]
}

/// One row of a menu, 1 to 3 lines high. The one the user is on is a solid bar.
fn menu_row(
    theme: &Theme,
    label: &str,
    value: Value,
    here: bool,
    height: u16,
    width: u16,
) -> Vec<Line<'static>> {
    let (marker, [back, forth]) = if here {
        ("▶", [" ◀ ", " ▶"])
    } else {
        (" ", ["   ", "  "])
    };
    let [above, value, below] = value;
    let mut lines: [Line; 3] = std::array::from_fn(|_| " ".repeat(20).into());
    lines[0].extend(above);
    lines[1] = format!(" {marker} {:<14}{back}", label.to_uppercase()).into();
    lines[1].extend(value);
    lines[1].push_span(forth);
    lines[2].extend(below);
    if here {
        for line in &mut lines {
            let rest = (width as usize).saturating_sub(line.width());
            line.push_span(" ".repeat(rest));
            line.style = theme.here();
        }
    }
    match height {
        1 => lines[1..2].to_vec(),
        2 => lines[..2].to_vec(),
        _ => lines.to_vec(),
    }
}

/// A solid bar, filled up to `value` of 40.
fn gauge(theme: &Theme, value: u8, text: String, here: bool, wide: bool) -> Value {
    let length = if wide { 40 } else { 20 };
    let on = (value.min(40) as usize * length).div_ceil(40);
    let color = if here { Color::Black } else { theme.value };
    let fill = |block: &str, rest: &str| {
        let empty = rest.repeat(length - on);
        let empty = if here { empty.into() } else { empty.dim() };
        vec![block.repeat(on).fg(color), empty]
    };
    let mut value = [fill("▄", " "), fill("█", SLASH), fill("▀", " ")];
    value[1].push(format!(" {text}").bold());
    value
}

/// Three lines, or two if not `tall`. The note goes below if there is no room beside it.
fn button(
    text: &str,
    style: Style,
    note: Span<'static>,
    tall: bool,
    wide: bool,
) -> Vec<Line<'static>> {
    let text = format!("   {text}   ");
    let empty = " ".repeat(text.chars().count());
    let block = |text: String| Line::from(vec!["   ".into(), Span::styled(text, style)]);
    let mut lines = vec![block(text)];
    if tall {
        lines.insert(0, block(empty.clone()));
        lines.push(block(empty));
    }
    if wide {
        lines[tall as usize].extend(["   ".into(), note]);
    } else {
        lines.push(Line::from(vec!["   ".into(), note]));
    }
    lines
}

fn action(theme: &Theme, action: Action, tall: bool, wide: bool) -> Vec<Line<'static>> {
    let (style, note) = if action.done {
        (theme.bar(), action.note.green())
    } else {
        (theme.go(), action.note.yellow())
    };
    button(&action.button, style, note, tall, wide)
}

fn note(text: &str) -> Line<'static> {
    format!("   {text}").dim().into()
}

/// The keyboard is the stage, with the controls below it.
fn draw_lighting(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let [left, _, right] = Layout::horizontal([
        Constraint::Length(22),
        Constraint::Length(1),
        Constraint::Min(30),
    ])
    .areas(area);
    draw_effects(app, theme, frame, left);

    // Both title bars take a line.
    let room = Rect {
        height: right.height.saturating_sub(2),
        ..right
    };
    let (lines, scale) = app.fit_preview(room, |h| lighting_lines(app, theme, h, right.width));
    let mut controls = right;
    if let Some(scale) = scale {
        // What is left over becomes space around the keyboard.
        let height = right.height - lines.len() as u16 - 1;
        let [stage, below] =
            Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(right);
        controls = below;
        let caption = preview::caption(app.effect().name);
        let stage = panel(theme, frame, stage, caption, false);
        let keyboard = Rect::new(
            stage.x + (stage.width - scale.width()) / 2,
            stage.y + (stage.height - scale.height()) / 2,
            scale.width(),
            scale.height(),
        );
        app.preview().draw(scale, keyboard, frame.buffer_mut());
    }
    let here = app.pane == Pane::Settings;
    let controls = panel(theme, frame, controls, "Settings", here);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), controls);
}

fn draw_effects(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(theme, frame, area, "Effect", here);
    let items = EFFECTS.iter().map(|e| ListItem::new(e.name));
    let style = if here {
        theme.here()
    } else {
        theme.bar().add_modifier(Modifier::BOLD)
    };
    let mut state = ListState::default().with_selected(Some(app.effect));
    let list = List::new(items)
        .highlight_symbol("▶ ")
        .highlight_style(style);
    frame.render_stateful_widget(list, room, &mut state);
}

/// The settings, the note about the side lights and the Apply button.
fn lighting_lines(app: &App, theme: &Theme, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    let mut lines: Vec<Line> = SETTINGS
        .iter()
        .enumerate()
        .flat_map(|(i, setting)| {
            let here = app.pane == Pane::Settings && i == app.setting;
            let percent = |v: u8| gauge(theme, v.min(100) * 2 / 5, format!("{v:>3}%"), here, wide);
            let value = match setting {
                Setting::Color => color_value(app),
                Setting::Speed => percent(app.speed),
                Setting::Brightness => percent(app.brightness),
                Setting::Zone => plain(zone_name(app.zone)),
            };
            menu_row(theme, setting.name(), value, here, height, width)
        })
        .collect();
    if app.zone != ZoneArg::Keys {
        lines.push(note(SIDES_NOTE));
    }
    lines.extend(action(theme, app.apply_lighting(), height > 1, wide));
    lines
}

fn color_value(app: &App) -> Value {
    let text = app.color_text();
    match app.effective_color() {
        Some([r, g, b]) if app.typing.is_none() => {
            let swatch = |block: &str| vec![block.repeat(6).fg(Color::Rgb(r, g, b))];
            let mut value = [swatch("▄"), swatch("█"), swatch("▀")];
            value[1].push(format!(" {text}").bold());
            value
        }
        _ => plain(text),
    }
}

fn draw_actuation(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(theme, frame, area, "Actuation", here);
    let lines = tallest(room, |height| {
        actuation_lines(app, theme, height, room.width)
    });
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), room);
}

fn actuation_lines(app: &App, theme: &Theme, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    let mut lines: Vec<Line> = TRAVEL_ROWS
        .iter()
        .enumerate()
        .flat_map(|(i, label)| {
            let here = app.pane == Pane::Main && i == app.travel_row;
            // The gauge goes up to 4 mm, the full travel.
            let travel = |t: Travel| gauge(theme, t.tenths(), t.to_string(), here, wide);
            let value = match i {
                0 => travel(app.point),
                1 => plain(if app.rapid_on { "on" } else { "off" }.bold()),
                _ if !app.rapid_on => plain(NEEDS_RAPID),
                2 => travel(app.rapid.press),
                _ => travel(app.rapid.release),
            };
            menu_row(theme, label, value, here, height, width)
        })
        .collect();
    lines.extend(action(theme, app.apply_actuation(), height > 1, wide));
    if height > 1 {
        lines.push(Line::default());
    }
    lines.extend(TRAVEL_NOTES.map(note));
    lines
}

fn draw_profiles(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(theme, frame, area, "Profiles", here);
    let lines = tallest(room, |height| {
        let rows = (0..3u8).flat_map(|n| {
            let chosen = app.selected_profile == n;
            let active = if app.active_profile == Some(n) {
                "● active"
            } else {
                ""
            };
            profile_row(theme, n, active, chosen, here, height, room.width)
        });
        let button = action(theme, app.switch_profile(), height > 1, room.width >= WIDE);
        rows.chain([Line::default()]).chain(button).collect()
    });
    frame.render_widget(Paragraph::new(lines), room);
}

/// The chosen profile keeps its marker and a dark bar when the user is elsewhere.
fn profile_row(
    theme: &Theme,
    n: u8,
    active: &'static str,
    chosen: bool,
    here: bool,
    height: u16,
    width: u16,
) -> Vec<Line<'static>> {
    let marker = if chosen { "▶" } else { " " };
    let text = format!(" {marker} PROFILE {}     {active}", n + 1);
    let mut lines = vec![Line::default(); height as usize];
    lines[height as usize / 2] = text.into();
    if chosen {
        let style = if here {
            theme.here()
        } else {
            theme.bar().add_modifier(Modifier::BOLD)
        };
        for line in &mut lines {
            let rest = (width as usize).saturating_sub(line.width());
            line.push_span(" ".repeat(rest));
            line.style = style;
        }
    }
    lines
}

/// Like a table of scores.
fn draw_device(app: &App, theme: &Theme, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(theme, frame, area, "Device", here);
    let lines = tallest(room, |height| {
        let mut lines = Vec::new();
        for (label, value) in &app.rows {
            lines.push(Line::from(vec![
                format!("   {:<16}", label.to_uppercase()).fg(theme.value),
                value.clone().bold(),
            ]));
            if height > 1 {
                lines.push(Line::default());
            }
        }
        if lines.is_empty() {
            lines.extend([format!("   {NO_DEVICE_NOTE}").into(), Line::default()]);
        }
        if height > 1 {
            let what = "reads the keyboard again".into();
            lines.extend(button("r  Refresh", theme.bar().bold(), what, true, true));
        }
        lines.extend([Line::default(), note(DEVICE_NOTE)]);
        lines
    });
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), room);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text the app can show there has pixels, and rows of the same width.
    #[test]
    fn has_all_letters() {
        let names = EFFECTS.iter().map(|e| e.name).chain(SCREENS);
        for c in names
            .flat_map(str::chars)
            .chain("0123456789abcdef#%._+".chars())
        {
            let c = c.to_ascii_uppercase();
            let rows: Vec<_> = glyph(c).split('/').collect();
            assert!(
                rows.len() == 5 && rows.iter().all(|r| r.len() == rows[0].len()),
                "{c}"
            );
            assert!(rows.concat().contains('#'), "{c}");
        }
    }
}
