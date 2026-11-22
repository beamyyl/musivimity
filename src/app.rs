use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    time::Instant,
};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    widgets::TableState,
};

use crate::jobs::{Event, Job, Msg, Status};
use crate::settings::{self, Settings, Source, expand_tilde, tilde};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// typing a link or search
    Input,
    /// `:`
    Command,
    /// `p`: the download folder
    Dir,
    /// y/n: quit while downloading
    ConfirmQuit,
    Help,
}

pub struct App {
    pub settings: Settings,
    pub jobs: Vec<Job>,
    pub state: TableState,
    pub mode: Mode,
    pub line: String,
    pub message: Option<(String, bool, Instant)>,
    pending: String,
    history: Vec<String>,
    history_idx: Option<usize>,
    next_id: usize,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub quit: bool,
}

impl App {
    pub fn new(settings: Settings) -> App {
        let (tx, rx) = mpsc::channel();
        App {
            settings,
            jobs: vec![],
            state: TableState::default(),
            mode: Mode::Normal,
            line: String::new(),
            message: None,
            pending: String::new(),
            history: vec![],
            history_idx: None,
            next_id: 0,
            tx,
            rx,
            quit: false,
        }
    }

    pub fn info(&mut self, s: impl Into<String>) {
        self.message = Some((s.into(), false, Instant::now()));
    }

    pub fn err(&mut self, s: impl Into<String>) {
        self.message = Some((s.into(), true, Instant::now()));
    }

    pub fn running(&self) -> usize {
        self.jobs.iter().filter(|j| j.is_active()).count()
    }

    /// Queue a download for each link (or one search) in `text`.
    pub fn add(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        // several links pasted at once: one download each; anything else is one search
        let inputs: Vec<String> = if words.len() > 1 && words.iter().all(|w| Source::of_link(w).is_some()) {
            words.iter().map(|w| w.to_string()).collect()
        } else {
            vec![text.to_string()]
        };
        // the equalizer, worked out now: eq=spotify reads Spotify's settings as they are today
        let eq_filter = match self.settings.eq.bands() {
            Ok(Some(b)) => Some(crate::eq::filter(&b)),
            Ok(None) if matches!(self.settings.eq, crate::eq::Eq::Spotify(_)) => {
                self.info("Spotify's equalizer is turned off, so this downloads without one");
                None
            }
            Ok(None) => None,
            Err(e) => return self.err(format!("{e} (e turns the equalizer off)")),
        };
        for input in inputs {
            // the same song twice at once would fight over the same files
            if self.jobs.iter().any(|j| j.input == input && matches!(j.status, Status::Queued | Status::Running)) {
                self.info(format!("already in the list: {input}"));
                continue;
            }
            let s = &self.settings;
            // a link says where it's from; search text goes to the chosen source
            let source = Source::of_link(&input).unwrap_or(s.source);
            self.jobs.push(Job {
                id: self.next_id,
                input,
                source,
                format: s.format,
                dir: s.dir.clone(),
                covers: s.covers,
                subfolders: s.subfolders,
                status: Status::Queued,
                title: None,
                percent: 0.0,
                done: 0,
                total: 0,
                last_dir: None,
                pgid: Default::default(),
                eq_filter: eq_filter.clone(),
            });
            self.next_id += 1;
        }
        if !self.jobs.is_empty() {
            self.state.select(Some(self.jobs.len() - 1));
        }
        self.schedule();
    }

    /// Start queued downloads while there are free slots.
    pub fn schedule(&mut self) {
        let mut free = self.settings.parallel.saturating_sub(self.running());
        for j in &mut self.jobs {
            if free == 0 {
                break;
            }
            if j.status == Status::Queued {
                j.start(self.tx.clone());
                free -= 1;
            }
        }
    }

    pub fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            let Some(j) = self.jobs.iter_mut().find(|j| j.id == m.id) else { continue };
            match m.event {
                Event::Title(t) => {
                    j.title = Some(t);
                    j.percent = 0.0;
                }
                Event::Percent(p) => j.percent = p,
                Event::Total(n) => j.total = n,
                Event::Song(path) => {
                    j.done += 1;
                    j.percent = 1.0;
                    if let Some(dir) = path.as_ref().and_then(|p| p.parent()) {
                        j.last_dir = Some(dir.to_path_buf());
                    }
                }
                Event::Finished(res) => {
                    if j.status == Status::Cancelled {
                        continue;
                    }
                    j.status = match res {
                        // yt-dlp --ignore-errors: some songs of a playlist may have failed
                        Ok(()) => Status::Done,
                        Err(_) if j.done > 0 => Status::Done,
                        Err(e) => Status::Failed(e),
                    };
                }
            }
        }
        self.schedule();
    }

    fn cur(&self) -> usize {
        self.state.selected().unwrap_or(0)
    }

    fn move_to(&mut self, i: usize) {
        if !self.jobs.is_empty() {
            self.state.select(Some(i.min(self.jobs.len() - 1)));
        }
    }

    fn move_by(&mut self, d: isize) {
        let i = (self.cur() as isize + d).max(0) as usize;
        self.move_to(i);
    }

    pub fn on_paste(&mut self, text: &str) {
        match self.mode {
            Mode::Input | Mode::Command | Mode::Dir => self.line.push_str(text.trim_end_matches('\n')),
            // pasting a link anywhere queues it
            Mode::Normal => {
                self.add(text);
                let n = self.jobs.len();
                self.info(format!("queued ({n} in the list)"));
            }
            _ => {}
        }
    }

    pub fn on_key(&mut self, mut k: KeyEvent) {
        // Esc typed quickly before a key arrives as Alt+key: handle it as both
        if k.modifiers.contains(KeyModifiers::ALT) && matches!(k.code, KeyCode::Char(_)) {
            self.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            k.modifiers.remove(KeyModifiers::ALT);
        }
        match self.mode {
            Mode::Help => self.mode = Mode::Normal,
            Mode::ConfirmQuit => {
                self.mode = Mode::Normal;
                if matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                    for j in &mut self.jobs {
                        j.cancel();
                    }
                    self.quit = true;
                }
            }
            Mode::Input | Mode::Command | Mode::Dir => self.key_line(k),
            Mode::Normal => self.key_normal(k),
        }
    }

    fn key_normal(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let pending = std::mem::take(&mut self.pending);
        if let KeyCode::Char(c) = k.code {
            match (pending.as_str(), c) {
                ("d", 'd') => return self.remove(),
                ("g", 'g') => return self.move_to(0),
                ("Z", 'Z') | ("Z", 'Q') => return self.ask_quit(),
                ("", 'd' | 'g' | 'Z') if !ctrl => {
                    self.pending.push(c);
                    return;
                }
                _ => {}
            }
        }
        match k.code {
            KeyCode::Char('c') if ctrl => self.ask_quit(),
            KeyCode::Char('q') => self.ask_quit(),
            KeyCode::Char('i') | KeyCode::Char('a') | KeyCode::Char('/') | KeyCode::Char('o') => self.start_line(Mode::Input, ""),
            KeyCode::Char('s') => {
                self.settings.source = self.settings.source.toggle();
                let l = self.settings.source.label();
                self.info(format!("searches go to {l}; links always go where they're from"));
            }
            KeyCode::Char('f') => {
                self.settings.format = self.settings.format.toggle();
                let f = self.settings.format;
                self.info(match f {
                    crate::settings::Format::Flac => "flac (from YouTube: the best audio there is, converted; not truly lossless)",
                    crate::settings::Format::Mp3 => "mp3",
                });
            }
            KeyCode::Char('e') => {
                use crate::eq::Eq;
                let s = &mut self.settings;
                s.eq = match (&s.eq, &s.last_custom_eq) {
                    (Eq::Off, _) => Eq::Spotify(0.0),
                    (Eq::Spotify(x), _) if *x == 0.0 => Eq::Spotify(crate::eq::DEFAULT_EXTRA_BASS),
                    (Eq::Spotify(_), Some(c)) => c.clone(),
                    _ => Eq::Off,
                };
                let msg = match s.eq.bands() {
                    Ok(Some(b)) if matches!(s.eq, Eq::Spotify(_)) => {
                        let g: Vec<String> = b.iter().map(|b| format!("{:+.0}", b.gain)).collect();
                        let what = if s.eq == Eq::Spotify(0.0) { "your Spotify one" } else { "your Spotify one, more bass" };
                        format!("equalizer: {what} ({} dB), baked into new downloads", g.join(" "))
                    }
                    Ok(None) if matches!(s.eq, Eq::Spotify(_)) => "equalizer: spotify, but it's turned off in Spotify".into(),
                    Ok(_) => format!("equalizer: {}", s.eq.name()),
                    Err(e) => return self.err(e),
                };
                self.info(msg);
            }
            KeyCode::Char('p') => {
                let d = tilde(&self.settings.dir);
                self.start_line(Mode::Dir, &d);
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_by(-1),
            KeyCode::Char('G') | KeyCode::End => self.move_to(usize::MAX),
            KeyCode::Home => self.move_to(0),
            KeyCode::Char('x') => self.clear_finished(),
            KeyCode::Char('r') => self.retry(),
            KeyCode::Enter => self.open_folder(),
            KeyCode::Char('?') | KeyCode::F(1) => self.mode = Mode::Help,
            KeyCode::Char(':') => self.start_line(Mode::Command, ""),
            _ => {}
        }
    }

    fn start_line(&mut self, mode: Mode, initial: &str) {
        self.mode = mode;
        self.line = initial.to_string();
        self.history_idx = None;
    }

    fn key_line(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let mode = self.mode;
        match k.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Char('c') if ctrl => self.mode = Mode::Normal,
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                let line = std::mem::take(&mut self.line);
                if mode == Mode::Command && !line.trim().is_empty() {
                    self.history.retain(|h| h != &line);
                    self.history.push(line.clone());
                }
                match mode {
                    Mode::Input => {
                        self.add(&line);
                        // stay ready for the next one
                        if !line.trim().is_empty() {
                            self.start_line(Mode::Input, "");
                        }
                    }
                    Mode::Dir => self.set_dir(&line),
                    _ => self.execute(&line),
                }
            }
            KeyCode::Backspace => {
                if self.line.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Char('u') if ctrl => self.line.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.line.trim_end().len();
                let cut = self.line[..t].rfind([' ', '/']).map(|i| i + 1).unwrap_or(0);
                self.line.truncate(cut);
            }
            KeyCode::Tab if mode == Mode::Dir => self.complete_dir(),
            KeyCode::Up | KeyCode::Down if mode == Mode::Command && !self.history.is_empty() => {
                let n = self.history.len();
                let i = match (self.history_idx, k.code == KeyCode::Up) {
                    (None, true) => n - 1,
                    (None, false) => return,
                    (Some(i), true) => i.saturating_sub(1),
                    (Some(i), false) if i + 1 >= n => {
                        self.history_idx = None;
                        self.line.clear();
                        return;
                    }
                    (Some(i), false) => i + 1,
                };
                self.history_idx = Some(i);
                self.line = self.history[i].clone();
            }
            KeyCode::Char(c) => self.line.push(c),
            _ => {}
        }
    }

    fn complete_dir(&mut self) {
        let typed = self.line.clone();
        let (parent, prefix) = match typed.rfind('/') {
            Some(i) => (typed[..=i].to_string(), typed[i + 1..].to_string()),
            None => (String::new(), typed.clone()),
        };
        let dir = if parent.is_empty() { PathBuf::from(".") } else { expand_tilde(&parent) };
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let mut names: Vec<String> = rd
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&prefix) && (prefix.starts_with('.') || !n.starts_with('.')))
            .collect();
        names.sort();
        match names.len() {
            0 => {}
            1 => self.line = format!("{parent}{}/", names[0]),
            _ => {
                let common = names.iter().skip(1).fold(names[0].clone(), |acc, n| {
                    acc.chars().zip(n.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect()
                });
                self.line = format!("{parent}{common}");
                self.info(names.join("  "));
            }
        }
    }

    fn set_dir(&mut self, s: &str) {
        if s.trim().is_empty() {
            return;
        }
        let p = expand_tilde(s);
        match std::fs::create_dir_all(&p) {
            Ok(()) => {
                self.settings.dir = p;
                let d = tilde(&self.settings.dir);
                self.info(format!("saving to {d}"));
            }
            Err(e) => self.err(format!("{}: {e}", p.display())),
        }
    }

    fn remove(&mut self) {
        if self.jobs.is_empty() {
            return;
        }
        let i = self.cur();
        let mut j = self.jobs.remove(i);
        if j.is_active() {
            j.cancel();
            self.info("cancelled");
        }
        if self.jobs.is_empty() {
            self.state.select(None);
        } else {
            self.move_to(i);
        }
        self.schedule();
    }

    fn retry(&mut self) {
        let i = self.cur();
        let Some(j) = self.jobs.get_mut(i) else { return };
        if matches!(j.status, Status::Failed(_) | Status::Cancelled | Status::Done) {
            j.status = Status::Queued;
            j.title = None;
            self.schedule();
        }
    }

    fn clear_finished(&mut self) {
        let before = self.jobs.len();
        self.jobs.retain(|j| matches!(j.status, Status::Queued | Status::Running));
        let n = before - self.jobs.len();
        self.move_to(self.cur());
        if self.jobs.is_empty() {
            self.state.select(None);
        }
        self.info(format!("cleared {n}"));
    }

    /// Enter: the folder the download went to, in your file manager
    fn open_folder(&mut self) {
        let dir = self
            .jobs
            .get(self.cur())
            .and_then(|j| j.last_dir.clone().or_else(|| Some(j.dir.clone())))
            .unwrap_or_else(|| self.settings.dir.clone());
        let res = Command::new("xdg-open").arg(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        match res {
            Ok(mut c) => {
                std::thread::spawn(move || c.wait());
                self.info(format!("opened {}", tilde(&dir)));
            }
            Err(e) => self.err(format!("xdg-open: {e}")),
        }
    }

    fn ask_quit(&mut self) {
        if self.running() > 0 {
            self.mode = Mode::ConfirmQuit;
        } else {
            self.quit = true;
        }
    }

    pub fn execute(&mut self, line: &str) {
        let line = line.trim();
        let (cmd, rest) = line.split_once(char::is_whitespace).map(|(c, r)| (c, r.trim())).unwrap_or((line, ""));
        match cmd {
            "" => {}
            "q" | "quit" | "x" => self.ask_quit(),
            "q!" | "qa!" => {
                for j in &mut self.jobs {
                    j.cancel();
                }
                self.quit = true;
            }
            "w" | "write" => self.write(),
            "wq" => {
                self.write();
                self.ask_quit();
            }
            "add" | "a" | "get" => self.add(rest),
            "dir" | "cd" | "path" if rest.is_empty() => {
                let d = tilde(&self.settings.dir);
                self.info(format!("saving to {d}"));
            }
            "dir" | "cd" | "path" => self.set_dir(rest),
            "clear" => self.clear_finished(),
            "retry" => self.retry(),
            "help" | "h" => self.mode = Mode::Help,
            "set" | "se" if rest.is_empty() => {
                let s = self.settings.summary();
                self.info(s);
            }
            "set" | "se" => match self.settings.command_set(rest) {
                Ok(()) => {
                    let s = self.settings.summary();
                    self.info(s);
                }
                Err(e) => self.err(e),
            },
            _ => self.err(format!("not a command: {cmd} (:add, :dir, :set, :w, :q)")),
        }
    }

    fn write(&mut self) {
        let path = settings::config_file();
        let res = path.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::write(&path, self.settings.to_rc()));
        match res {
            Ok(_) => self.info(format!("saved {}", tilde(&path))),
            Err(e) => self.err(format!("{}: {e}", path.display())),
        }
    }
}
