//! Draws the app as a game's heads-up display in the colors of an RGB keyboard. What the user is on
//! is written huge at the top, and is a solid bar across its panel below, like in an arcade menu.
use super::*;
use crate::preview;
use ratatui::{
    buffer::Buffer,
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

/// Where the user is. `light_up` turns it into a rainbow if the terminal can show that.
const ACCENT: Color = Color::Cyan;
const HERE: Style = Style::new()
    .fg(Color::Black)
    .bg(ACCENT)
    .add_modifier(Modifier::BOLD);
/// Title bars, and what was chosen in a panel the user is not in.
const BAR: Style = Style::new().fg(Color::White).bg(Color::DarkGray);
/// A button that changes the keyboard.
const GO: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::Green)
    .add_modifier(Modifier::BOLD);

/// Switches on the RGB: the accent becomes a flowing rainbow, and the others exact colors. Works
/// on the finished frame, so the rest can use the 16 colors all terminals have.
fn light_up(app: &App, buf: &mut Buffer) {
    if !app.rgb {
        return;
    }
    for at in buf.area.positions() {
        // Lines are about twice as tall as columns are wide.
        let along = (at.x as f32 + 2.0 * at.y as f32) / 60.0;
        let shade = |color, white| match color {
            ACCENT => Some(preview::rainbow(along, app.time, white)),
            Color::DarkGray => Some([0.23, 0.24, 0.3]),
            Color::Green => Some([0.2, 0.9, 0.45]),
            _ => None,
        };
        let cell = &mut buf[at];
        // Lighter behind text.
        if let Some(face) = shade(cell.bg, 0.4) {
            cell.set_bg(preview::to_color(face));
        }
        let solid = |c| ('▀'..='▟').contains(&c) || c == '╱';
        if cell.symbol().starts_with(solid) {
            if let Some(edge) = shade(cell.fg, 0.2) {
                cell.set_fg(preview::to_color(edge));
            }
        }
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

/// Remembers what is where, for the mouse.
fn target(app: &App, area: Rect, target: Target) {
    app.targets.borrow_mut().push((area, target));
}

/// The line on which `text` was drawn, `left` columns into the panel. Looking for it is safer than
/// counting, because long lines wrap.
fn find(frame: &mut Frame, room: Rect, left: u16, text: &str) -> Option<u16> {
    let buf = frame.buffer_mut();
    let x = room.x + left;
    (room.top()..room.bottom()).find(|y| {
        text.chars()
            .zip(x..)
            .all(|(c, x)| x < room.right() && buf[(x, *y)].symbol().starts_with(c))
    })
}

/// The area of something `height` lines tall with its text on line `y`.
fn around(room: Rect, y: u16, height: u16) -> Rect {
    Rect {
        y: y.saturating_sub(height / 2),
        height,
        ..room
    }
    .intersection(room)
}

/// Makes rows clickable, given their labels and what a click on them hits.
fn row_targets(app: &App, frame: &mut Frame, room: Rect, rows: &[(String, Target)]) {
    let lines: Vec<_> = rows
        .iter()
        .map(|(label, _)| find(frame, room, 3, label))
        .collect();
    // All rows are equally tall.
    let height = match lines[..] {
        [Some(first), Some(second), ..] => second - first,
        _ => 1,
    };
    for (line, (_, what)) in lines.into_iter().zip(rows) {
        if let Some(y) = line {
            target(app, around(room, y, height), *what);
        }
    }
}

/// A row made by `menu_row`, for `row_targets`.
fn value_row(i: usize, label: &str, gauge: bool, room: Rect) -> (String, Target) {
    let area = ValueArea {
        start: room.x + 20,
        gauge: match gauge {
            true => gauge_length(room.width >= WIDE) as u16,
            false => 0,
        },
    };
    (label.to_uppercase(), Target::Row(i, area))
}

fn button_target(app: &App, frame: &mut Frame, room: Rect, text: &str, what: Target) {
    let Some(y) = find(frame, room, 6, text) else {
        return;
    };
    let buf = frame.buffer_mut();
    let color = |y| buf[(room.x + 3, y)].bg;
    let tall = y > room.y && color(y - 1) == color(y);
    let area = around(room, y, if tall { 3 } else { 1 });
    let block = Rect {
        x: room.x + 3,
        width: text.chars().count() as u16 + 6,
        ..area
    };
    target(app, block.intersection(room), what);
}

pub fn draw(app: &App, frame: &mut Frame) {
    app.targets.borrow_mut().clear();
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

    draw_tabs(app, frame, tabs);
    draw_strip(app, frame, strip);
    draw_hero(app, frame, hero, large);
    match app.screen {
        0 => draw_lighting(app, frame, body),
        1 => draw_profiles(app, frame, body),
        2 => draw_actuation(app, frame, body),
        _ => draw_device(app, frame, body),
    }
    draw_status(app, frame, status);
    frame.render_widget(footer(app), keys);
    light_up(app, frame.buffer_mut());
}

fn name(app: &App) -> Line<'static> {
    let letters = " GIMMICTL ".chars().zip(0u8..).map(|(c, i)| {
        let color = if app.rgb {
            preview::to_color(preview::rainbow(i as f32 / 10.0, app.time, 0.25))
        } else {
            Color::White
        };
        c.to_string().fg(color).bold()
    });
    Line::from_iter(letters)
}

/// One solid bar with the name, the screens and the profile.
fn draw_tabs(app: &App, frame: &mut Frame, area: Rect) {
    let mut line = name(app);
    if area.width >= 100 {
        line.push_span(SLASH.repeat(3).fg(ACCENT));
        line.push_span("  ");
    }
    let mut chosen = (0, 0);
    for (i, name) in SCREENS.iter().enumerate() {
        let (marker, style) = match (i == app.screen, app.pane) {
            (true, Pane::Tabs) => ("▶", HERE),
            (true, _) => ("▶", Style::new().fg(ACCENT).bold()),
            _ => (" ", Style::new()),
        };
        let text = format!("{marker} {} {} ", i + 1, name.to_uppercase());
        let at = Rect::new(
            area.x + line.width() as u16,
            area.y,
            text.chars().count() as u16,
            area.height,
        );
        target(app, at.intersection(area), Target::Tab(i));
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
    frame.render_widget(Paragraph::new("").style(BAR), area);
    if app.pane == Pane::Tabs {
        // The whole height of the bar.
        let tab = Rect::new(area.x + chosen.0, area.y, chosen.1, area.height);
        let style = HERE;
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
fn draw_strip(app: &App, frame: &mut Frame, area: Rect) {
    let lights = (0..area.width).map(|x| {
        let color = if app.rgb {
            preview::to_color(preview::rainbow(x as f32 / 80.0, app.time, 0.1))
        } else {
            ACCENT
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
        (Pane::Tabs, _) => SCREENS[app.screen].into(),
        _ if app.on_button => app.button_name().into(),
        (_, 3) if app.polling.unlocked => format!("{} Hz", app.hz()),
        (_, 3) => SCREENS[app.screen].into(),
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

fn draw_hero(app: &App, frame: &mut Frame, area: Rect, large: bool) {
    let text = hero_text(app).to_uppercase();
    let width = area.width.saturating_sub(2) as usize;
    let fits = |rows: &Vec<String>| rows.iter().all(|row| row.chars().count() <= width);
    let rows = Some(pixels(&text, true))
        .filter(|rows| large && fits(rows))
        .unwrap_or_else(|| pixels(&text, false));
    if !fits(&rows) {
        return; // the footer has it too
    }
    let on_color =
        app.pane == Pane::Settings && !app.on_button && SETTINGS[app.setting] == Setting::Color;
    let color = match app.effective_color() {
        Some([r, g, b]) if on_color && app.rgb => Color::Rgb(r, g, b),
        _ => ACCENT,
    };
    let height = rows.len() as u16;
    let lines = rows.into_iter().map(|row| {
        let rest = width.saturating_sub(row.chars().count() + 2);
        let slashes = SLASH.repeat(rest).fg(Color::DarkGray);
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
fn panel(frame: &mut Frame, area: Rect, title: &str, here: bool) -> Rect {
    let [top, room] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let (marker, style) = if here { ("▶", HERE) } else { (" ", BAR) };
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

fn draw_status(app: &App, frame: &mut Frame, area: Rect) {
    let (title, mood) = app.status_title();
    let room = panel(frame, area, &title, false);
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

fn footer(app: &App) -> Line<'static> {
    let mut line = Line::from(Span::styled(format!(" {} ", app.place()), HERE));
    for (key, what) in app.hints() {
        line.push_span("  ");
        line.push_span(key.fg(ACCENT).bold());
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
fn menu_row(label: &str, value: Value, here: bool, height: u16, width: u16) -> Vec<Line<'static>> {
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
            line.style = HERE;
        }
    }
    match height {
        1 => lines[1..2].to_vec(),
        2 => lines[..2].to_vec(),
        _ => lines.to_vec(),
    }
}

fn gauge_length(wide: bool) -> usize {
    if wide {
        40
    } else {
        20
    }
}

/// A solid bar, filled up to `value` of 40.
fn gauge(app: &App, value: u8, text: String, here: bool, wide: bool) -> Value {
    let length = gauge_length(wide);
    let on = (value.min(40) as usize * length).div_ceil(40);
    let color = |i: usize| match i as f32 / (length - 1) as f32 {
        _ if here => Color::Black,
        at if app.rgb => preview::to_color([at, 0.85 - 0.6 * at, 1.0 - 0.2 * at]),
        _ => ACCENT,
    };
    let fill = |block: &str, rest: &str| {
        let empty = rest.repeat(length - on);
        let empty = if here { empty.into() } else { empty.dim() };
        let lit = (0..on).map(|i| block.to_string().fg(color(i)));
        lit.chain([empty]).collect()
    };
    let mut value: Value = [fill("▄", " "), fill("█", SLASH), fill("▀", " ")];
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
    let text = format!(" {text}   ");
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

fn action(app: &App, action: Action, tall: bool, wide: bool) -> Vec<Line<'static>> {
    let (style, note) = if action.done {
        (BAR, action.note.green())
    } else {
        (GO, action.note.yellow())
    };
    if app.on_button {
        return button(&format!("▶ {}", action.button), HERE, note, tall, wide);
    }
    button(&format!("  {}", action.button), style, note, tall, wide)
}

fn note(text: &str) -> Line<'static> {
    format!("   {text}").dim().into()
}

/// The keyboard is the stage, with the controls below it.
fn draw_lighting(app: &App, frame: &mut Frame, area: Rect) {
    let [left, _, right] = Layout::horizontal([
        Constraint::Length(22),
        Constraint::Length(1),
        Constraint::Min(30),
    ])
    .areas(area);
    draw_effects(app, frame, left);

    // Both title bars take a line.
    let room = Rect {
        height: right.height.saturating_sub(2),
        ..right
    };
    let (lines, scale) = app.fit_preview(room, |h| lighting_lines(app, h, right.width));
    let mut controls = right;
    if let Some(scale) = scale {
        // What is left over becomes space around the keyboard.
        let height = right.height - lines.len() as u16 - 1;
        let [stage, below] =
            Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(right);
        controls = below;
        let caption = preview::caption(app.effect().name);
        let stage = panel(frame, stage, caption, false);
        let keyboard = Rect::new(
            stage.x + (stage.width - scale.width()) / 2,
            stage.y + (stage.height - scale.height()) / 2,
            scale.width(),
            scale.height(),
        );
        app.preview().draw(scale, keyboard, frame.buffer_mut());
    }
    let here = app.pane == Pane::Settings;
    let controls = panel(frame, controls, "Settings", here);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), controls);
    let rows: Vec<_> = SETTINGS
        .iter()
        .enumerate()
        .map(|(i, setting)| {
            let gauge = matches!(setting, Setting::Speed | Setting::Brightness);
            value_row(i, setting.name(), gauge, controls)
        })
        .collect();
    row_targets(app, frame, controls, &rows);
    let text = app.apply_lighting().button;
    button_target(app, frame, controls, &text, Target::Button);
}

fn draw_effects(app: &App, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(frame, area, "Effect", here);
    let items = EFFECTS.iter().map(|e| ListItem::new(e.name));
    let style = if here {
        HERE
    } else {
        BAR.add_modifier(Modifier::BOLD)
    };
    let mut state = ListState::default()
        .with_offset(app.first_effect.get())
        .with_selected(Some(app.effect));
    let list = List::new(items)
        .highlight_symbol("▶ ")
        .highlight_style(style);
    frame.render_stateful_widget(list, room, &mut state);
    app.first_effect.set(state.offset());
    for (y, i) in (room.top()..room.bottom()).zip(state.offset()..EFFECTS.len()) {
        let line = Rect {
            y,
            height: 1,
            ..room
        };
        target(app, line, Target::Effect(i));
    }
}

/// The settings, the note about the side lights and the Apply button.
fn lighting_lines(app: &App, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    let mut lines: Vec<Line> = SETTINGS
        .iter()
        .enumerate()
        .flat_map(|(i, setting)| {
            let here = app.pane == Pane::Settings && !app.on_button && i == app.setting;
            let percent = |v: u8| gauge(app, v.min(100) * 2 / 5, format!("{v:>3}%"), here, wide);
            let value = match setting {
                Setting::Color => color_value(app),
                Setting::Speed => percent(app.speed),
                Setting::Brightness => percent(app.brightness),
                Setting::Zone => plain(zone_name(app.zone)),
            };
            menu_row(setting.name(), value, here, height, width)
        })
        .collect();
    if app.zone != ZoneArg::Keys {
        lines.push(note(SIDES_NOTE));
    }
    lines.extend(action(app, app.apply_lighting(), height > 1, wide));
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

fn draw_actuation(app: &App, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(frame, area, "Actuation", here);
    let lines = tallest(room, |height| actuation_lines(app, height, room.width));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), room);
    let rows: Vec<_> = TRAVEL_ROWS
        .iter()
        .enumerate()
        .map(|(i, label)| value_row(i, label, i == 0 || i > 1 && app.rapid_on, room))
        .collect();
    row_targets(app, frame, room, &rows);
    let text = app.apply_actuation().button;
    button_target(app, frame, room, &text, Target::Button);
}

fn actuation_lines(app: &App, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    let mut lines: Vec<Line> = TRAVEL_ROWS
        .iter()
        .enumerate()
        .flat_map(|(i, label)| {
            let here = app.pane == Pane::Main && !app.on_button && i == app.travel_row;
            // The gauge goes up to 4 mm, the full travel.
            let travel = |t: Travel| gauge(app, t.tenths(), t.to_string(), here, wide);
            let value = match i {
                0 => travel(app.point),
                1 => plain(if app.rapid_on { "on" } else { "off" }.bold()),
                _ if !app.rapid_on => plain(NEEDS_RAPID),
                2 => travel(app.rapid.press),
                _ => travel(app.rapid.release),
            };
            menu_row(label, value, here, height, width)
        })
        .collect();
    lines.extend(action(app, app.apply_actuation(), height > 1, wide));
    if height > 1 {
        lines.push(Line::default());
    }
    lines.extend(app.travel_notes().map(note));
    lines
}

fn draw_profiles(app: &App, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(frame, area, "Profiles", here);
    let lines = tallest(room, |height| {
        let rows = (0..3u8).flat_map(|n| {
            let chosen = app.selected_profile == n;
            let active = if app.active_profile == Some(n) {
                "● active"
            } else {
                ""
            };
            profile_row(
                n,
                active,
                chosen,
                here && !app.on_button,
                height,
                room.width,
            )
        });
        let button = action(app, app.switch_profile(), height > 1, room.width >= WIDE);
        rows.chain([Line::default()]).chain(button).collect()
    });
    frame.render_widget(Paragraph::new(lines), room);
    let rows = [0, 1, 2].map(|n| (format!("PROFILE {}", n + 1), Target::Profile(n)));
    row_targets(app, frame, room, &rows);
    let text = app.switch_profile().button;
    button_target(app, frame, room, &text, Target::Button);
}

/// The chosen profile keeps its marker and a dark bar when the user is elsewhere.
fn profile_row(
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
            HERE
        } else {
            BAR.add_modifier(Modifier::BOLD)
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
fn draw_device(app: &App, frame: &mut Frame, area: Rect) {
    let here = app.pane == Pane::Main;
    let room = panel(frame, area, "Device", here);
    let unlocked = app.polling.unlocked;
    let lines = tallest(room, |height| {
        let mut lines = Vec::new();
        if unlocked {
            let value = plain(format!("{} Hz", app.hz()).bold());
            let here = here && !app.on_button;
            lines.extend(menu_row(POLLING_RATE, value, here, height, room.width));
            let wide = room.width >= WIDE;
            lines.extend(action(app, app.apply_polling(), height > 1, wide));
            if height > 1 {
                lines.push(Line::default());
            }
        }
        for (label, value) in &app.rows {
            let mut value = value.clone();
            if *label == POLLING_RATE {
                if unlocked {
                    continue; // shown above
                }
                value = format!("{value}, {POLLING_LOCKED}");
            }
            lines.push(Line::from(vec![
                format!("   {:<16}", label.to_uppercase()).fg(ACCENT),
                value.bold(),
            ]));
            if height > 2 {
                lines.push(Line::default());
            }
        }
        if app.rows.is_empty() {
            lines.extend([format!("   {NO_DEVICE_NOTE}").into(), Line::default()]);
        }
        if height > 1 {
            let what = "reads the keyboard again".into();
            lines.extend(button("  r  Refresh", BAR.bold(), what, true, true));
        }
        lines.extend([Line::default(), note(DEVICE_NOTE)]);
        lines
    });
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), room);
    if unlocked {
        row_targets(app, frame, room, &[value_row(0, POLLING_RATE, false, room)]);
        let text = app.apply_polling().button;
        button_target(app, frame, room, &text, Target::Button);
    }
    button_target(app, frame, room, "r  Refresh", Target::Refresh);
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
