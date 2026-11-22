//! Downloads: each one runs yt-dlp or spotdl in the background and reports back over a channel.

use std::{
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
        mpsc::Sender,
    },
};

use crate::settings::{Format, Source};

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

pub struct Job {
    pub id: usize,
    /// what was typed or pasted
    pub input: String,
    pub source: Source,
    pub format: Format,
    pub dir: PathBuf,
    pub covers: bool,
    pub subfolders: bool,
    pub status: Status,
    /// the song being downloaded now
    pub title: Option<String>,
    /// 0..1 of the current song
    pub percent: f32,
    /// songs finished / in the list (playlists, albums)
    pub done: usize,
    pub total: usize,
    /// the folder the last song went to
    pub last_dir: Option<PathBuf>,
    /// the process group, to cancel it (0: not running)
    pub pgid: Arc<AtomicI32>,
    /// ffmpeg filters for the equalizer
    pub eq_filter: Option<String>,
}

pub enum Event {
    Title(String),
    Percent(f32),
    Total(usize),
    /// a song finished, with its file if known
    Song(Option<PathBuf>),
    Finished(Result<(), String>),
}

pub struct Msg {
    pub id: usize,
    pub event: Event,
}

impl Job {
    pub fn is_active(&self) -> bool {
        matches!(self.status, Status::Running)
    }

    /// Start it in the background.
    pub fn start(&mut self, tx: Sender<Msg>) {
        self.status = Status::Running;
        self.percent = 0.0;
        self.done = 0;
        self.total = 0;
        let (prog, args) = match self.source {
            Source::Youtube => ("yt-dlp".to_string(), self.ytdlp_args()),
            Source::Spotify => (spotdl_path().unwrap_or("spotdl".into()), self.spotdl_args()),
        };
        let id = self.id;
        let source = self.source;
        let pgid = self.pgid.clone();
        let dir = self.dir.clone();
        std::thread::spawn(move || {
            let res = run(&prog, &args, &dir, source, id, &tx, &pgid);
            pgid.store(0, Ordering::SeqCst);
            let _ = tx.send(Msg { id, event: Event::Finished(res) });
        });
    }

    pub fn cancel(&mut self) {
        let pg = self.pgid.load(Ordering::SeqCst);
        if pg > 0 {
            // the whole group: yt-dlp's ffmpeg too
            unsafe { libc::kill(-pg, libc::SIGTERM) };
        }
        self.status = Status::Cancelled;
    }

    fn ytdlp_args(&self) -> Vec<String> {
        let input = if Source::of_link(&self.input).is_some() {
            self.input.clone()
        } else {
            // plain text: the first YouTube result
            format!("ytsearch1:{}", self.input)
        };
        let name = "%(artist,creator,uploader|Unknown)s - %(title)s.%(ext)s";
        let is_search = Source::of_link(&self.input).is_none();
        let mut a: Vec<String> = [
            "--extract-audio",
            "--audio-format",
            self.format.name(),
            "--audio-quality",
            "0",
            "--embed-metadata",
            // "Artist - Topic" channels are YouTube Music's: the artist is the part before
            "--replace-in-metadata",
            "uploader",
            " - Topic$",
            "",
            "--newline",
            "--no-colors",
            "--ignore-errors",
            "--no-overwrites",
            "--no-simulate",
            // --print makes yt-dlp quiet, which also hides progress
            "--progress",
            "--progress-template",
            "download:MV%% %(progress._percent_str)s",
            "--print",
            "before_dl:MVT %(n_entries|0)s %(title)s",
            "--print",
            "after_move:MVD %(filepath)s",
            "-o",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // songs of a playlist or album: a folder named after it; a single song: "./", the folder
        // itself. A search counts as a playlist to yt-dlp, so not for those
        a.push(if self.subfolders && !is_search { format!("%(playlist_title|.)s/{name}") } else { name.to_string() });
        if self.covers {
            a.extend(["--embed-thumbnail".into(), "--convert-thumbnails".into(), "jpg".into()]);
        }
        if let Some(f) = &self.eq_filter {
            // in the same ffmpeg run that converts to mp3 / flac
            a.extend(["--postprocessor-args".into(), format!("ExtractAudio:-af {f}")]);
        }
        a.push("--".into());
        a.push(input);
        a
    }

    fn spotdl_args(&self) -> Vec<String> {
        let name = "{artists} - {title}.{output-ext}";
        let out = if self.subfolders { format!("{{list-name}}/{name}") } else { name.to_string() };
        let mut a: Vec<String> = vec!["download".into(), self.input.clone(), "--format".into(), self.format.name().into()];
        a.extend(["--output".into(), self.dir.join(out).to_string_lossy().into_owned()]);
        if !self.covers {
            a.push("--skip-album-art".into());
        }
        if let Some(f) = &self.eq_filter {
            a.extend(["--ffmpeg-args".into(), format!("-af {f}")]);
        }
        a
    }
}

/// spotdl from PATH, or where `uv tool install` / `pipx install` put it
pub fn spotdl_path() -> Option<String> {
    which("spotdl").or_else(|| {
        let p = dirs::home_dir()?.join(".local/bin/spotdl");
        p.exists().then(|| p.to_string_lossy().into_owned())
    })
}

pub fn which(prog: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(prog)).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

fn run(
    prog: &str,
    args: &[String],
    dir: &Path,
    source: Source,
    id: usize,
    tx: &Sender<Msg>,
    pgid: &AtomicI32,
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut child = Command::new(prog)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PYTHONUNBUFFERED", "1")
        .process_group(0)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound if source == Source::Spotify => {
                "spotdl isn't installed: uv tool install spotdl (or pipx install spotdl)".to_string()
            }
            std::io::ErrorKind::NotFound => format!("{prog} isn't installed"),
            _ => format!("{prog}: {e}"),
        })?;
    pgid.store(child.id() as i32, Ordering::SeqCst);

    // errors come on stderr: keep the last one for the status
    let stderr = child.stderr.take().unwrap();
    let err_tx = tx.clone();
    let errs = std::thread::spawn(move || {
        let mut last = None;
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let line = strip_ansi(&line);
            if let Some(e) = line.strip_prefix("ERROR: ") {
                last = Some(e.to_string());
            } else if source == Source::Spotify {
                // spotdl logs everything to stderr
                parse_spotdl(&line, id, &err_tx, &mut last);
            }
        }
        last
    });

    let stdout = child.stdout.take().unwrap();
    let mut last_err = None;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let line = strip_ansi(&line);
        match source {
            Source::Youtube => parse_ytdlp(&line, id, tx),
            Source::Spotify => parse_spotdl(&line, id, tx, &mut last_err),
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = errs.join().ok().flatten().or(last_err);
    if status.success() {
        return Ok(());
    }
    Err(err.unwrap_or_else(|| format!("{prog} exited with {status}")))
}

fn send(tx: &Sender<Msg>, id: usize, event: Event) {
    let _ = tx.send(Msg { id, event });
}

fn parse_ytdlp(line: &str, id: usize, tx: &Sender<Msg>) {
    if let Some(p) = line.strip_prefix("MV% ") {
        if let Ok(v) = p.trim().trim_end_matches('%').trim().parse::<f32>() {
            send(tx, id, Event::Percent(v / 100.0));
        }
    } else if let Some(rest) = line.strip_prefix("MVT ") {
        let (n, title) = rest.split_once(' ').unwrap_or(("0", rest));
        if let Ok(n) = n.parse::<usize>() {
            if n > 0 {
                send(tx, id, Event::Total(n));
            }
        }
        send(tx, id, Event::Title(title.to_string()));
    } else if let Some(path) = line.strip_prefix("MVD ") {
        send(tx, id, Event::Song(Some(PathBuf::from(path))));
    }
}

/// spotdl's log: `Found 12 songs in Name (Playlist)`, `Downloaded "Artist - Title": url`,
/// `Skipping Artist - Title (file already exists)`, and errors.
fn parse_spotdl(line: &str, id: usize, tx: &Sender<Msg>, last_err: &mut Option<String>) {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("Found ") {
        if let Some(n) = rest.split_whitespace().next().and_then(|n| n.parse::<usize>().ok()) {
            send(tx, id, Event::Total(n));
        }
    } else if let Some(rest) = line.strip_prefix("Downloaded \"") {
        let title = rest.split('"').next().unwrap_or("").to_string();
        send(tx, id, Event::Title(title));
        send(tx, id, Event::Song(None));
    } else if let Some(rest) = line.strip_prefix("Skipping ") {
        send(tx, id, Event::Title(rest.to_string()));
        send(tx, id, Event::Song(None));
    } else if line.contains("Error") || line.contains("error:") {
        *last_err = Some(line.to_string());
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // ESC [ ... letter
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn job(input: &str, source: Source) -> Job {
        Job {
            id: 0,
            input: input.into(),
            source,
            format: Format::Flac,
            dir: "/m".into(),
            covers: true,
            subfolders: true,
            status: Status::Queued,
            title: None,
            percent: 0.0,
            done: 0,
            total: 0,
            last_dir: None,
            pgid: Default::default(),
            eq_filter: None,
        }
    }

    #[test]
    fn ytdlp_args() {
        let a = job("daft punk one more time", Source::Youtube).ytdlp_args();
        assert_eq!(a.last().unwrap(), "ytsearch1:daft punk one more time");
        assert!(a.windows(2).any(|w| w[0] == "--audio-format" && w[1] == "flac"));
        let a = job("https://youtu.be/x", Source::Youtube).ytdlp_args();
        assert_eq!(a.last().unwrap(), "https://youtu.be/x");
        assert!(a.iter().any(|s| s.starts_with("%(playlist_title|.)s/")));
        let a = job("some words", Source::Youtube).ytdlp_args();
        assert!(!a.iter().any(|s| s.starts_with("%(playlist_title")), "a search isn't an album");
    }

    #[test]
    fn spotdl_args() {
        let a = job("https://open.spotify.com/album/x", Source::Spotify).spotdl_args();
        assert_eq!(&a[..4], ["download", "https://open.spotify.com/album/x", "--format", "flac"]);
        assert_eq!(a[5], "/m/{list-name}/{artists} - {title}.{output-ext}");
        let mut j = job("x", Source::Spotify);
        j.eq_filter = Some("volume=-3dB".into());
        assert!(j.spotdl_args().ends_with(&["--ffmpeg-args".into(), "-af volume=-3dB".into()]));
        let mut j = job("x", Source::Youtube);
        j.eq_filter = Some("volume=-3dB".into());
        assert!(j.ytdlp_args().windows(2).any(|w| w[0] == "--postprocessor-args" && w[1] == "ExtractAudio:-af volume=-3dB"));
    }

    #[test]
    fn parsing() {
        let (tx, rx) = mpsc::channel();
        parse_ytdlp("MV%  42.5%", 1, &tx);
        parse_ytdlp("MVT 12 One More Time", 1, &tx);
        parse_ytdlp("MVD /m/Daft Punk - One More Time.flac", 1, &tx);
        let mut err = None;
        parse_spotdl("Found 3 songs in Discovery (Album)", 1, &tx, &mut err);
        parse_spotdl("Downloaded \"Daft Punk - Aerodynamic\": https://music.youtube.com/x", 1, &tx, &mut err);
        drop(tx);
        let ev: Vec<Event> = rx.into_iter().map(|m| m.event).collect();
        assert!(matches!(ev[0], Event::Percent(p) if (p - 0.425).abs() < 1e-4));
        assert!(matches!(ev[1], Event::Total(12)));
        assert!(matches!(&ev[2], Event::Title(t) if t == "One More Time"));
        assert!(matches!(&ev[3], Event::Song(Some(p)) if p.ends_with("Daft Punk - One More Time.flac")));
        assert!(matches!(ev[4], Event::Total(3)));
        assert!(matches!(&ev[5], Event::Title(t) if t == "Daft Punk - Aerodynamic"));
        assert_eq!(strip_ansi("\x1b[32mok\x1b[0m\r"), "ok");
    }
}
