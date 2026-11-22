use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Cell, Clear, Paragraph, Row, Table},
};

use crate::app::{App, Mode};
use crate::jobs::Status;
use crate::settings::{Format, Source, tilde};

const ACCENT: Color = Color::Magenta;
const DIM: Color = Color::DarkGray;

pub fn draw(f: &mut Frame, app: &mut App) {
    let [top, input, list, status, cmd] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());
    draw_top(f, app, top);
    draw_input(f, app, input);
    draw_list(f, app, list);
    draw_status(f, app, status);
    draw_cmdline(f, app, cmd);
    if app.mode == Mode::Help {
        draw_help(f, f.area());
    }
}

/// a choice of two, the chosen one lit up
fn toggle<'a>(key: &'a str, options: [&'a str; 2], chosen: usize) -> Vec<Span<'a>> {
    let mut v = vec![Span::styled(format!("{key} "), Style::new().fg(DIM))];
    for (i, o) in options.iter().enumerate() {
        let st = if i == chosen {
            Style::new().fg(Color::Black).bg(ACCENT).bold()
        } else {
            Style::new().fg(DIM)
        };
        v.push(Span::styled(format!(" {o} "), st));
    }
    v
}

fn draw_top(f: &mut Frame, app: &App, area: Rect) {
    let s = &app.settings;
    let mut spans = vec![Span::styled(" musivimity ", Style::new().fg(Color::Black).bg(ACCENT).bold()), Span::raw("   ")];
    spans.extend(toggle("s", ["YouTube", "Spotify"], (s.source == Source::Spotify) as usize));
    spans.push(Span::raw("   "));
    spans.extend(toggle("f", ["mp3", "flac"], (s.format == Format::Flac) as usize));
    spans.push(Span::raw("   "));
    spans.push(Span::styled("e ", Style::new().fg(DIM)));
    let (eq, lit) = match &s.eq {
        crate::eq::Eq::Off => ("eq off".to_string(), false),
        e => (format!("eq {}", if e.name().len() > 12 { "custom".into() } else { e.name() }), true),
    };
    let st = if lit { Style::new().fg(Color::Black).bg(ACCENT).bold() } else { Style::new().fg(DIM) };
    spans.push(Span::styled(format!(" {eq} "), st));
    spans.push(Span::raw("   "));
    spans.push(Span::styled("p ", Style::new().fg(DIM)));
    spans.push(Span::styled(tilde(&s.dir), Style::new().fg(Color::Blue).bold()));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let typing = app.mode == Mode::Input;
    let border = if typing { ACCENT } else { DIM };
    let title = format!(
        " link or search ({}) ",
        if typing { "Enter downloads, Esc stops typing" } else { "i to type, or just paste a link" }
    );
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border))
        .title(title);
    let text = if typing {
        Line::raw(app.line.clone())
    } else {
        let src = app.settings.source.label();
        Line::styled(format!("a YouTube or Spotify link (song, album, playlist), or words to search {src} for"), Style::new().fg(DIM))
    };
    let inner = block.inner(area);
    f.render_widget(Paragraph::new(text).block(block), area);
    if typing {
        let x = inner.x + (app.line.chars().count() as u16).min(inner.width.saturating_sub(1));
        f.set_cursor_position((x, inner.y));
    }
}

fn bar(p: f32, width: usize) -> String {
    let full = ((p.clamp(0.0, 1.0)) * width as f32).round() as usize;
    format!("{}{}", "█".repeat(full), "░".repeat(width - full))
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect) {
    let rows: Vec<Row> = app
        .jobs
        .iter()
        .map(|j| {
            let (icon, color, state) = match &j.status {
                Status::Queued => ("…", DIM, "queued".to_string()),
                Status::Running => ("↓", Color::Yellow, format!("{} {:>3.0}%", bar(j.percent, 10), j.percent * 100.0)),
                Status::Done => ("✓", Color::Green, "done".to_string()),
                Status::Failed(e) => ("✗", Color::Red, e.clone()),
                Status::Cancelled => ("–", DIM, "cancelled".to_string()),
            };
            let count = match (j.done, j.total) {
                (d, t) if t <= 1 && d <= 1 => String::new(),
                (d, 0) => format!("{d} songs"),
                (d, t) => format!("{d}/{t}"),
            };
            let name = match &j.title {
                Some(t) if t != &j.input => format!("{t}  ·  {}", j.input),
                _ => j.input.clone(),
            };
            let src = match j.source {
                Source::Youtube => "YT",
                Source::Spotify => "SP",
            };
            Row::new(vec![
                Cell::from(Span::styled(icon, Style::new().fg(color).bold())),
                Cell::from(Span::styled(
                    format!("{src} {}{}", j.format.name(), if j.eq_filter.is_some() { "+eq" } else { "" }),
                    Style::new().fg(DIM),
                )),
                Cell::from(name),
                Cell::from(Span::styled(count, Style::new().fg(Color::Cyan))),
                Cell::from(Span::styled(state, Style::new().fg(color))),
            ])
        })
        .collect();
    let empty = app.jobs.is_empty();
    let table = Table::new(
        rows,
        [Constraint::Length(1), Constraint::Length(11), Constraint::Fill(1), Constraint::Length(7), Constraint::Length(30)],
    )
    .row_highlight_style(Style::new().bg(Color::Rgb(45, 40, 60)))
    .block(
        Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(DIM))
            .title(format!(" downloads ({}) ", app.jobs.len())),
    );
    f.render_stateful_widget(table, area, &mut app.state);
    if empty {
        let r = Rect { x: area.x + 2, y: area.y + 1, width: area.width.saturating_sub(4), height: 1 };
        f.render_widget(Paragraph::new(Line::styled("nothing yet: press i, paste a link, press Enter", Style::new().fg(DIM))), r);
    }
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let (mode, color) = match app.mode {
        Mode::Input | Mode::Dir => ("INSERT", Color::Green),
        Mode::Command => ("COMMAND", Color::Yellow),
        _ => ("NORMAL", ACCENT),
    };
    let running = app.running();
    let queued = app.jobs.iter().filter(|j| j.status == Status::Queued).count();
    let right = format!("{running} downloading · {queued} queued ");
    let left = Line::from(vec![
        Span::styled(format!(" {mode} "), Style::new().fg(Color::Black).bg(color).bold()),
        Span::styled("  ? help", Style::new().fg(DIM)),
    ]);
    let [l, r] = Layout::horizontal([Constraint::Min(0), Constraint::Length(right.len() as u16)]).areas(area);
    f.render_widget(Paragraph::new(left), l);
    f.render_widget(Paragraph::new(Span::styled(right, Style::new().fg(DIM))), r);
}

fn draw_cmdline(f: &mut Frame, app: &App, area: Rect) {
    let prompt = match app.mode {
        Mode::Command => ":",
        Mode::Dir => "save to: ",
        Mode::ConfirmQuit => {
            let n = app.running();
            let line = Line::styled(format!("{n} downloads still running. Stop them and quit? [y/N]"), Style::new().fg(Color::Red).bold());
            f.render_widget(Paragraph::new(line), area);
            return;
        }
        _ => {
            if let Some((msg, err, _)) = &app.message {
                let st = if *err { Style::new().fg(Color::Red) } else { Style::new() };
                f.render_widget(Paragraph::new(Line::styled(msg.clone(), st)), area);
            }
            return;
        }
    };
    let text = format!("{prompt}{}", app.line);
    let mut spans = vec![Span::raw(text.clone())];
    if let Some((msg, false, _)) = &app.message {
        if app.mode == Mode::Dir {
            spans.push(Span::styled(format!("    {msg}"), Style::new().fg(DIM)));
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
    let x = area.x + (text.chars().count() as u16).min(area.width.saturating_sub(1));
    f.set_cursor_position((x, area.y));
}

const HELP: &[(&str, &str)] = &[
    ("i a o /", "type a link or search; Enter downloads it"),
    ("(paste)", "pasting a link queues it right away"),
    ("s", "YouTube / Spotify, for searches (links go where they're from)"),
    ("f", "mp3 / flac"),
    ("e", "equalizer: off / Spotify's / Spotify's + more bass / your own bands"),
    ("p", "the folder to save to (Tab completes)"),
    ("j k gg G", "move"),
    ("Enter", "open the download's folder"),
    ("r", "retry"),
    ("dd", "remove (and stop it, if it's running)"),
    ("x", "clear finished downloads"),
    (":set", "source=spotify format=flac dir=~/Music parallel=2 covers subfolders"),
    (":w", "save the settings to ~/.config/musivimity/musivimityrc"),
    ("q ZZ :q", "quit (asks if downloads are running)"),
];

fn draw_help(f: &mut Frame, area: Rect) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(k, d)| {
            Line::from(vec![
                Span::styled(format!(" {k:<10}"), Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
                Span::raw(*d),
            ])
        })
        .chain([Line::raw(""), Line::styled(" any key closes this", Style::new().fg(DIM))])
        .collect();
    let w = lines.iter().map(|l| l.width() as u16).max().unwrap_or(0).saturating_add(4).min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let r = Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h };
    f.render_widget(Clear, r);
    let block = Block::new().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::new().fg(ACCENT)).title(" musivimity ");
    f.render_widget(Paragraph::new(lines).block(block), r);
}
