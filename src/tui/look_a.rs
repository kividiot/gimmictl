//! Look A: the whole app is made of keycaps, and the lit one is where the user is.
use super::*;
use crate::preview;
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Layout},
    style::{Color, Modifier, Style, Stylize},
    text::Span,
    widgets::{Block, BorderType, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

/// `light_up` turns this color into a rainbow if the terminal can show it.
const ACCENT: Color = Color::Cyan;
/// A lit keycap.
const HERE: Style = Style::new()
    .fg(Color::Black)
    .bg(ACCENT)
    .add_modifier(Modifier::BOLD);
/// A keycap that is not lit.
const CAP: Style = Style::new().fg(Color::White).bg(Color::DarkGray);
/// A button that changes the keyboard.
const GO: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::Green)
    .add_modifier(Modifier::BOLD);
/// The name in pixels. Drawn with two columns or half a line per pixel, depending on the room.
const LOGO: [&str; 5] = [
    "#### # #   # #   # # #### ### #  ",
    "#    # ## ## ## ## # #     #  #  ",
    "# ## # # # # # # # # #     #  #  ",
    "#  # # #   # #   # # #     #  #  ",
    "#### # #   # #   # # ####  #  ###",
];
const DIGITS: [[&str; 5]; 3] = [
    [" # ", "## ", " # ", " # ", "###"],
    ["###", "  #", "###", "#  ", "###"],
    ["###", "  #", "###", "  #", "###"],
];
/// Pane width from which gauges are a row of keys, and notes fit next to a button.
const WIDE: u16 = 90;

/// How much of the header fits.
#[derive(Clone, Copy, PartialEq)]
enum Header {
    Compact,
    Medium,
    Large,
}

impl Header {
    fn for_size(area: Rect) -> Self {
        match (area.width, area.height) {
            (100.., 40..) => Self::Large,
            (80.., 30..) => Self::Medium,
            _ => Self::Compact,
        }
    }

    fn logo_height(self) -> u16 {
        match self {
            Self::Compact => 1,
            Self::Medium => 3,
            Self::Large => 6,
        }
    }
}

pub fn draw(app: &App, frame: &mut Frame) {
    let size = Header::for_size(frame.area());
    let [logo, tabs, body, status, keys] = Layout::vertical([
        Constraint::Length(size.logo_height()),
        Constraint::Length(if size == Header::Compact { 2 } else { 3 }),
        Constraint::Min(6),
        // A dry run lists every report here.
        Constraint::Length(if app.dry_run { 8 } else { 4 }),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_logo(app, frame, logo, size);
    draw_tabs(app, frame, tabs);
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

/// Switches on the RGB: lit caps and borders get a flowing rainbow, the others exact colors.
/// Works on the finished frame, so the rest can use the 16 colors all terminals have.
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
        if cell.symbol().starts_with(|c| ('▀'..='▟').contains(&c)) {
            if let Some(mut edge) = shade(cell.fg, 0.2) {
                if cell.modifier.contains(Modifier::DIM) {
                    edge = edge.map(|v| v * 0.5);
                    cell.modifier.remove(Modifier::DIM);
                }
                cell.set_fg(preview::to_color(edge));
            }
        }
    }
}

/// A keycap as three lines: half a line of its top, the text, and the edge below in shadow.
fn cap(text: impl Into<String>, style: Style) -> [Span<'static>; 3] {
    let text = text.into();
    let width = text.chars().count();
    let edge = Style::new().fg(style.bg.unwrap_or(Color::Reset));
    [
        Span::styled("▄".repeat(width), edge),
        Span::styled(text, style),
        Span::styled("▀".repeat(width), edge.dim()),
    ]
}

/// The name on one line.
fn small_logo(app: &App) -> Line<'static> {
    let letters = " GIMMICTL ".chars().zip(0u8..).map(|(c, i)| {
        let color = if app.rgb {
            preview::to_color(preview::rainbow(i as f32 / 10.0, app.time, 0.25))
        } else {
            ACCENT
        };
        Span::styled(c.to_string(), Style::new().fg(color).bold())
    });
    Line::from_iter(letters)
}

fn medium_logo() -> Vec<Line<'static>> {
    LOGO.chunks(2)
        .map(|rows| {
            let below = rows.get(1).copied().unwrap_or("").chars();
            let pixels = rows[0].chars().zip(below.chain(std::iter::repeat(' ')));
            pixels
                .map(|pixel| match pixel {
                    ('#', '#') => '█',
                    ('#', _) => '▀',
                    (_, '#') => '▄',
                    _ => ' ',
                })
                .collect::<String>()
                .fg(ACCENT)
                .into()
        })
        .collect()
}

/// The letters stand on a shadow, like keycaps.
fn large_logo() -> Vec<Line<'static>> {
    let row = |row: &str, pixel: &str| row.replace(' ', "  ").replace('#', pixel).fg(ACCENT);
    let mut lines: Vec<Line> = LOGO.iter().map(|r| row(r, "██").into()).collect();
    lines.push(row(LOGO[4], "▀▀").dim().into());
    lines
}

/// The name, and on the right the profile and whether this is a dry run.
fn draw_logo(app: &App, frame: &mut Frame, area: Rect, size: Header) {
    let [top, face, edge] = cap(format!("  {}  ", app.profile_text()), CAP.bold());
    let dry_run = if app.dry_run {
        format!(" {DRY_RUN_NOTE} ").yellow()
    } else {
        Span::default()
    };
    let (logo, facts): (Vec<Line>, Vec<Line>) = match size {
        Header::Compact => {
            let mut logo = small_logo(app);
            logo.push_span(dry_run);
            (vec![logo], vec![face.into()])
        }
        Header::Medium => (medium_logo(), vec![face.into(), dry_run.into()]),
        Header::Large => (
            large_logo(),
            vec![top.into(), face.into(), edge.into(), dry_run.into()],
        ),
    };
    frame.render_widget(Paragraph::new(logo), area);
    let width = facts.iter().map(Line::width).max().unwrap_or(0) as u16;
    let [_, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(width)]).areas(area);
    frame.render_widget(Paragraph::new(facts).alignment(Alignment::Right), right);
}

/// The screens as a row of keycaps.
fn draw_tabs(app: &App, frame: &mut Frame, area: Rect) {
    let mut lines: [Line; 3] = Default::default();
    for (i, name) in SCREENS.iter().enumerate() {
        let chosen = i == app.screen;
        let (marker, style) = match (chosen, app.pane) {
            (true, Pane::Tabs) => ("▶", HERE),
            (true, _) => ("▶", CAP.fg(ACCENT).bold()),
            _ => (" ", CAP),
        };
        let text = format!("{marker} {}  {}  ", i + 1, name.to_uppercase());
        let mut parts = cap(text, style);
        if chosen {
            // Light from below, also when the user is elsewhere.
            parts[2].style = Style::new().fg(ACCENT);
        }
        for (line, part) in lines.iter_mut().zip(parts) {
            line.extend([part, " ".into()]);
        }
    }
    // Without room for all of the cap, the top goes.
    let skip = lines.len().saturating_sub(area.height as usize);
    frame.render_widget(Paragraph::new(lines[skip..].to_vec()), area);
}

fn draw_status(app: &App, frame: &mut Frame, area: Rect) {
    let (title, mood) = app.status_title();
    let title = format!(" {title} ").bold();
    let (color, title, border) = match mood {
        Mood::Fine => (Color::Green, title.green(), Color::DarkGray),
        Mood::Busy => (Color::Yellow, title.black().on_yellow(), Color::Yellow),
        Mood::Failed => (Color::Red, title.black().on_red(), Color::Red),
    };
    frame.render_widget(
        Paragraph::new(app.status.join("\n"))
            .style(color)
            .wrap(Wrap { trim: true })
            .block(
                Block::bordered()
                    .border_type(BorderType::Thick)
                    .border_style(border)
                    .title(title),
            ),
        area,
    );
}

fn footer(app: &App) -> Line<'static> {
    let mut line = Line::from(Span::styled(format!(" {} ", app.place()), HERE));
    for (key, what) in app.hints() {
        line.push_span(" ");
        line.push_span(Span::styled(format!(" {key} "), CAP.bold()));
        line.push_span(format!(" {what}"));
    }
    line
}

/// A box that stands out when the user is in it.
fn pane_block(app: &App, title: &str, pane: Pane) -> Block<'static> {
    let title = format!(" {} ", title.to_uppercase());
    if app.pane == pane {
        Block::bordered()
            .border_type(BorderType::QuadrantOutside)
            .border_style(ACCENT)
            .title(Span::styled(title, HERE))
    } else {
        Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(Color::DarkGray)
            .title(title.bold())
    }
}

/// Selected rows keep a marker when the user is elsewhere, but are not lit.
fn row_style(app: &App, pane: Pane) -> Style {
    if app.pane == pane {
        HERE
    } else {
        CAP.bold()
    }
}

/// The value of a setting, as the line above the label and the one next to it.
type Value = [Vec<Span<'static>>; 2];

fn plain(value: impl Into<Span<'static>>) -> Value {
    [Vec::new(), vec![value.into()]]
}

/// A row with a value that ←→ change, highlighted if the user is on it.
fn setting_lines(label: &str, value: Value, here: bool, height: u16) -> Vec<Line<'static>> {
    let (marker, style) = if here { ("▶", HERE) } else { (" ", CAP) };
    let label = label.to_uppercase();
    let [top, face, edge] = cap(format!("{marker} {label:<14}"), style);
    let arrow = |a: &'static str| {
        if here {
            a.fg(ACCENT).bold()
        } else {
            " ".repeat(a.chars().count()).into()
        }
    };
    let [above, value] = value;
    let mut upper = Line::from(vec![top, "   ".into()]);
    upper.extend(above);
    let mut main = Line::from(vec![face, arrow(" ◀ ")]);
    main.extend(value);
    main.push_span(arrow(" ▶"));
    match height {
        1 => vec![main],
        2 => vec![upper, main],
        _ => vec![upper, main, edge.into()],
    }
}

/// A row of 20 keys, lit up to `value` of 40. Lit keys also stand taller than the others.
fn gauge(app: &App, value: u8, text: String, height: u16, wide: bool) -> Value {
    let (width, gap) = if wide { (2, " ") } else { (1, "") };
    let (lit, unlit) = if height > 1 {
        ("█", "▄")
    } else {
        ("▇", "▁")
    };
    let mut lines = Value::default();
    for key in 0..20u8 {
        let on = (value.saturating_sub(key * 2).min(2) as usize * width).div_ceil(2);
        let off = width - on;
        let color = if app.rgb {
            let at = key as f32 / 19.0;
            preview::to_color([at, 0.85 - 0.6 * at, 1.0 - 0.2 * at])
        } else {
            ACCENT
        };
        lines[0].push(format!("{}{}{gap}", "▄".repeat(on), " ".repeat(off)).fg(color));
        lines[1].push(lit.repeat(on).fg(color));
        lines[1].push(format!("{}{gap}", unlit.repeat(off)).fg(Color::DarkGray));
    }
    lines[1].push(format!(" {text}").bold());
    lines
}

/// Takes three lines, or four if `tall` and not `wide`.
fn button(
    text: &str,
    style: Style,
    note: Span<'static>,
    tall: bool,
    wide: bool,
) -> Vec<Line<'static>> {
    let parts = cap(format!("  {text}  "), style);
    let [top, face, edge] = parts.map(|part| Line::from(vec!["  ".into(), part]));
    let mut lines = vec![top, face];
    if tall {
        lines.push(edge);
    }
    if tall && wide {
        lines[1].extend(["   ".into(), note]);
    } else {
        lines.push(Line::from(vec!["  ".into(), note]));
    }
    lines
}

fn action(action: Action, tall: bool, wide: bool) -> Vec<Line<'static>> {
    let (style, note) = if action.done {
        (CAP, action.note.green())
    } else {
        (GO, action.note.yellow())
    };
    button(&action.button, style, note, tall, wide)
}

fn note(text: &str) -> Line<'static> {
    format!("  {text}").dim().into()
}

fn draw_lighting(app: &App, frame: &mut Frame, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Length(24), Constraint::Min(30)]).areas(area);
    draw_effects(app, frame, left);

    let mut block = pane_block(app, "Settings", Pane::Settings);
    let inner = block.inner(right);
    let (lines, scale) = app.fit_preview(inner, |h| lighting_lines(app, h, inner.width));
    if scale.is_some() {
        block = block.title_bottom(preview::caption(app.effect().name));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        right,
    );
    if let Some(scale) = scale {
        let area = Rect::new(
            inner.x + (inner.width - scale.width()) / 2,
            inner.bottom() - scale.height(),
            scale.width(),
            scale.height(),
        );
        app.preview().draw(scale, area, frame.buffer_mut());
    }
}

fn draw_effects(app: &App, frame: &mut Frame, area: Rect) {
    let block = pane_block(app, "Effect", Pane::Main);
    let inner = block.inner(area);
    // The chosen effect is a whole keycap if the list still fits.
    let tall = inner.height as usize >= EFFECTS.len() + 2;
    let width = inner.width as usize;
    let items = EFFECTS.iter().enumerate().map(|(i, e)| {
        if i != app.effect {
            return ListItem::new(format!("  {}", e.name));
        }
        let name = format!("{:<width$}", format!("▶ {}", e.name));
        let parts = cap(name, row_style(app, Pane::Main)).map(Line::from);
        let shown = if tall { &parts[..] } else { &parts[1..2] };
        ListItem::new(shown.to_vec())
    });
    let mut state = ListState::default().with_selected(Some(app.effect));
    frame.render_stateful_widget(List::new(items).block(block), area, &mut state);
}

/// The settings, the note about the side lights and the Apply button.
fn lighting_lines(app: &App, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    let percent = |v: u8| gauge(app, v.min(100) * 2 / 5, format!("{v:>3}%"), height, wide);
    let mut lines: Vec<Line> = SETTINGS
        .iter()
        .enumerate()
        .flat_map(|(i, setting)| {
            let value = match setting {
                Setting::Color => color_value(app),
                Setting::Speed => percent(app.speed),
                Setting::Brightness => percent(app.brightness),
                Setting::Zone => plain(zone_name(app.zone)),
            };
            let here = app.pane == Pane::Settings && i == app.setting;
            setting_lines(setting.name(), value, here, height)
        })
        .collect();
    if app.zone != ZoneArg::Keys {
        lines.push(note(SIDES_NOTE));
    }
    lines.extend(action(app.apply_lighting(), height > 1, wide));
    lines
}

fn color_value(app: &App) -> Value {
    let text = app.color_text();
    if app.typing.is_some() {
        return plain(text.yellow());
    }
    let Some([r, g, b]) = app.effective_color() else {
        return plain(text);
    };
    let swatch = Color::Rgb(r, g, b);
    [
        vec!["▄▄▄▄▄".fg(swatch)],
        vec!["█████ ".fg(swatch), text.bold()],
    ]
}

fn draw_actuation(app: &App, frame: &mut Frame, area: Rect) {
    let block = pane_block(app, "Actuation", Pane::Main);
    let inner = block.inner(area);
    let lines = tallest(inner, |height| actuation_lines(app, height, inner.width));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn actuation_lines(app: &App, height: u16, width: u16) -> Vec<Line<'static>> {
    let wide = width >= WIDE;
    // The gauge goes up to 4 mm, the full travel.
    let travel = |t: Travel| gauge(app, t.tenths(), t.to_string(), height, wide);
    let mut lines: Vec<Line> = TRAVEL_ROWS
        .iter()
        .enumerate()
        .flat_map(|(i, label)| {
            let value = match i {
                0 => travel(app.point),
                1 if app.rapid_on => plain("on".green().bold()),
                1 => plain("off"),
                _ if !app.rapid_on => plain(NEEDS_RAPID.dim()),
                2 => travel(app.rapid.press),
                _ => travel(app.rapid.release),
            };
            let here = app.pane == Pane::Main && i == app.travel_row;
            setting_lines(label, value, here, height)
        })
        .collect();
    lines.extend(action(app.apply_actuation(), height > 1, wide));
    if height > 1 {
        lines.push(Line::default());
    }
    lines.extend(TRAVEL_NOTES.map(note));
    lines
}

fn draw_profiles(app: &App, frame: &mut Frame, area: Rect) {
    let block = pane_block(app, "Profiles", Pane::Main);
    let inner = block.inner(area);
    let profiles = |height| (0..3).flat_map(move |n| profile_lines(app, n, height));
    let lines = [7, 3]
        .into_iter()
        .map(|height| {
            let button = action(app.switch_profile(), true, inner.width >= WIDE);
            profiles(height).chain(button).collect::<Vec<_>>()
        })
        .find(|lines| lines.len() <= inner.height as usize)
        // The footer also says what Enter does.
        .unwrap_or_else(|| profiles(if inner.height >= 9 { 3 } else { 1 }).collect());
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// A profile as a keycap of 1, 3 or 7 lines. The largest has its number in pixels.
fn profile_lines(app: &App, n: u8, height: u16) -> Vec<Line<'static>> {
    let (marker, style) = if app.selected_profile == n {
        ("▶", row_style(app, Pane::Main))
    } else {
        (" ", CAP)
    };
    let active = if app.active_profile == Some(n) {
        "● active"
    } else {
        ""
    };
    let name = format!("PROFILE {}   {active:<10}", n + 1);
    if height < 7 {
        let parts = cap(format!("{marker}  {name}"), style).map(Line::from);
        return if height == 1 {
            parts[1..2].to_vec()
        } else {
            parts.to_vec()
        };
    }
    let faces = DIGITS[n as usize].iter().enumerate().map(|(i, row)| {
        let digit = row.replace(' ', "  ").replace('#', "██");
        let (marker, name) = if i == 2 { (marker, &*name) } else { ("", "") };
        format!(" {marker:<3}{digit}    {name:<46}")
    });
    let faces: Vec<Line> = faces.map(|text| Span::styled(text, style).into()).collect();
    let [top, _, edge] = cap(" ".repeat(faces[0].width()), style).map(Line::from);
    [vec![top], faces, vec![edge]].concat()
}

fn draw_device(app: &App, frame: &mut Frame, area: Rect) {
    let block = pane_block(app, "Device", Pane::Main);
    let lines = tallest(block.inner(area), |height| device_lines(app, height));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn device_lines(app: &App, height: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (label, value) in &app.rows {
        let [top, face, _] = cap(format!(" {label:<16}"), CAP);
        if height > 1 {
            lines.push(top.into());
        }
        lines.push(Line::from(vec![face, format!("  {value}").into()]));
    }
    if lines.is_empty() {
        lines.push(format!("  {NO_DEVICE_NOTE}").into());
    }
    if height > 1 {
        let what = "reads the keyboard again".into();
        lines.extend(button("r  Refresh", CAP.bold(), what, true, true));
    }
    lines.push(Line::default());
    lines.push(note(DEVICE_NOTE));
    lines
}
