//! Drawing. Layout: title bar, heading, menu on the left, Info box on
//! the right, key help bar at the bottom.

use crate::app::{App, ListState, Mode, Pick};
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;

pub const TITLE: &str = concat!("Celestia Linux installer - celestia-install ", env!("CARGO_PKG_VERSION"));
const MENU_WIDTH: u16 = 26;

pub struct Theme {
    pub bar_bg: Color,
    pub bar_fg: Color,
    pub sel_bg: Color,
    pub sel_fg: Color,
    pub heading: Color,
    pub accent: Color,
    pub prompt: Color,
    pub error: Color,
}

impl Theme {
    /// The plain Linux console only has 16 colours, so it gets the
    /// nearest named ones.
    pub fn detect() -> Self {
        if is_linux_console() {
            // Colours 0-7 are the only backgrounds on the Linux console;
            // `set_console_palette` repaints them with the pastel colours.
            Theme {
                bar_bg: Color::Magenta,
                bar_fg: Color::Black,
                sel_bg: Color::Cyan,
                sel_fg: Color::Black,
                heading: Color::Green,
                accent: Color::Blue,
                prompt: Color::Yellow,
                error: Color::Red,
            }
        } else {
            Theme::truecolor()
        }
    }

    /// Pastel pink bars, teal selection and borders, mint headings and a
    /// gold prompt: the colours of the reference picture given by the user.
    pub fn truecolor() -> Self {
        Theme {
            bar_bg: Color::Rgb(242, 186, 253),
            bar_fg: Color::Rgb(58, 28, 72),
            sel_bg: Color::Rgb(99, 191, 219),
            sel_fg: Color::Rgb(10, 38, 50),
            heading: Color::Rgb(138, 224, 181),
            accent: Color::Rgb(124, 189, 236),
            prompt: Color::Rgb(247, 217, 136),
            error: Color::Rgb(240, 110, 110),
        }
    }

    fn bar(&self) -> Style {
        Style::default().bg(self.bar_bg).fg(self.bar_fg)
    }

    fn selection(&self) -> Style {
        Style::default().bg(self.sel_bg).fg(self.sel_fg).add_modifier(Modifier::BOLD)
    }
}

pub fn is_linux_console() -> bool {
    std::env::var("TERM").map(|t| t == "linux").unwrap_or(false)
}

/// The Linux console palette as (index, RGB hex). Same colours as the
/// true-colour theme.
pub const CONSOLE_PALETTE: [(char, &str); 8] = [
    ('0', "0c0c0c"),
    ('1', "f06e6e"),
    ('2', "8ae0b5"),
    ('3', "f7d988"),
    ('4', "7cbdec"),
    ('5', "f2bafd"),
    ('6', "63bfdb"),
    ('7', "dedede"),
];

/// Repaint the console's colours (Linux console only); `restore` puts
/// the default palette back.
pub fn set_console_palette(restore: bool) {
    use std::io::Write;
    let mut out = std::io::stdout();
    if restore {
        let _ = write!(out, "\x1b]R");
    } else {
        for (i, hex) in CONSOLE_PALETTE {
            let _ = write!(out, "\x1b]P{i}{hex}");
        }
    }
    let _ = out.flush();
}

fn draw_list(f: &mut Frame, area: Rect, list: &ListState, th: &Theme) {
    let visible = list.visible();
    // One entry per row, with a blank row before each group. Groups are
    // dropped while searching.
    let mut rows: Vec<Option<usize>> = Vec::new();
    for (pos, &i) in visible.iter().enumerate() {
        if list.items[i].gap && pos > 0 && list.filter.is_empty() {
            rows.push(None);
        }
        rows.push(Some(pos));
    }
    let height = area.height as usize;
    let sel_row = rows.iter().position(|r| *r == Some(list.sel)).unwrap_or(0);
    let offset = if rows.len() <= height { 0 } else { sel_row.saturating_sub(height.saturating_sub(2)).min(rows.len() - height) };
    let more_below = rows.len() > offset + height;
    let w = area.width as usize;

    let mut lines = Vec::new();
    for (n, row) in rows.iter().skip(offset).take(height).enumerate() {
        if more_below && n + 1 == height {
            lines.push(Line::from(format!("{:>w$}", "▼ ", w = w)));
            break;
        }
        lines.push(match row {
            None => Line::default(),
            Some(pos) => {
                let label = &list.items[visible[*pos]].label;
                if *pos == list.sel {
                    let text: String = format!("> {label}").chars().take(w).collect();
                    Line::styled(format!("{text:<w$}"), th.selection())
                } else {
                    Line::from(format!("  {label}").chars().take(w).collect::<String>())
                }
            }
        });
    }
    if visible.is_empty() {
        lines.push(Line::from("  No match"));
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn info_box<'a>(title: &'a str, th: &Theme) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th.accent))
        .title(Span::styled(format!(" {title} "), Style::default().fg(th.accent)))
}

pub fn draw(f: &mut Frame, app: &App, th: &Theme) {
    let area = f.area().inner(Margin { horizontal: 2, vertical: 1 });
    let [title, _, heading, sub, body, _, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    f.render_widget(Paragraph::new(TITLE).alignment(Alignment::Center).style(th.bar()), title);

    let (head, subtitle, keys) = match &app.mode {
        Mode::Menu => (
            "Set up your Celestia Linux installation".to_string(),
            "Configure each entry, then choose Install.".to_string(),
            "↑↓ move   Enter select   / search   Esc back",
        ),
        Mode::Pick { what, list } => (
            what.title().to_string(),
            if list.searching || !list.filter.is_empty() { format!("Search: {}_", list.filter) } else { "Choose one, then press Enter.".to_string() },
            "↑↓ move   Enter select   / search   Esc back",
        ),
        Mode::Text { field, .. } => (field.title().to_string(), "Type, then press Enter.".to_string(), "Enter confirm   Esc back"),
        Mode::Install { result, .. } => match result {
            None => ("Installing Celestia Linux".to_string(), "Do not turn off the computer.".to_string(), "Please wait…"),
            Some(Ok(())) => (
                if app.dry_run { "Dry run finished".to_string() } else { "Celestia Linux is installed".to_string() },
                if app.dry_run { "Nothing was written or changed.".to_string() } else { "Remove the installation media.".to_string() },
                if app.dry_run { "Enter quit" } else { "Enter reboot" },
            ),
            Some(Err(_)) => ("The installation failed".to_string(), "Nothing more will be written.".to_string(), "Enter back"),
        },
    };
    f.render_widget(Paragraph::new(format!("  {head}")).style(Style::default().fg(th.heading)), heading);
    f.render_widget(Paragraph::new(format!("  {subtitle}")), sub);
    f.render_widget(Paragraph::new(format!(" {keys}")).style(th.bar()), footer);

    if let Mode::Install { log, result } = &app.mode {
        let block = info_box("Progress", th);
        let inner = block.inner(body);
        let mut lines: Vec<Line> = log.iter().map(|l| Line::from(l.as_str())).collect();
        if let Some(Err(e)) = result {
            lines.push(Line::default());
            lines.push(Line::styled(format!("Error: {e}"), Style::default().fg(th.error)));
        }
        let skip = lines.len().saturating_sub(inner.height as usize);
        f.render_widget(Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()).block(block), body);
        return;
    }

    let [left, right] = Layout::horizontal([Constraint::Length(MENU_WIDTH), Constraint::Min(10)]).areas(body);
    let left = Rect { y: left.y + 1, height: left.height.saturating_sub(1), ..left };
    let left = Rect { width: left.width.saturating_sub(2), ..left };

    match &app.mode {
        Mode::Menu | Mode::Text { .. } => draw_list(f, left, &app.menu, th),
        Mode::Pick { list, .. } => draw_list(f, left, list, th),
        Mode::Install { .. } => {}
    }

    let (box_title, lines): (String, Vec<Line>) = match &app.mode {
        Mode::Menu => {
            let text = if app.notice.is_empty() {
                app.info(app.menu.selected().map(|i| i.value.as_str()).unwrap_or(""))
            } else {
                app.notice.clone()
            };
            ("Info".into(), text.into_iter().map(Line::from).collect())
        }
        Mode::Pick { what, .. } => {
            let text = if matches!(what, Pick::Confirm) { app.summary() } else { what.hint() };
            ("Info".into(), text.into_iter().map(Line::from).collect())
        }
        Mode::Text { field, buf, err } => {
            let shown = if field.secret() { "*".repeat(buf.chars().count()) } else { buf.clone() };
            let mut lines = vec![
                Line::from(field.hint()),
                Line::default(),
                Line::from(vec![Span::styled("> ", Style::default().fg(th.prompt)), Span::raw(format!("{shown}_"))]),
            ];
            if let Some(e) = err {
                lines.push(Line::default());
                lines.push(Line::styled(e.clone(), Style::default().fg(th.error)));
            }
            (field.label(), lines)
        }
        Mode::Install { .. } => unreachable!(),
    };
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(info_box(&box_title, th).padding(ratatui::widgets::Padding::horizontal(1))), right);
}
