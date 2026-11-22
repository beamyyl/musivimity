//! Options: `set source=spotify format=flac dir=~/Music` in musivimityrc, at the `:` prompt,
//! and as `--name=value` on the command line.

use std::path::{Path, PathBuf};

use crate::eq::Eq;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Youtube,
    Spotify,
}

impl Source {
    pub fn parse(s: &str) -> Option<Source> {
        match s.to_ascii_lowercase().as_str() {
            "youtube" | "yt" => Some(Source::Youtube),
            "spotify" | "sp" => Some(Source::Spotify),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Source::Youtube => "youtube",
            Source::Spotify => "spotify",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Youtube => "YouTube",
            Source::Spotify => "Spotify",
        }
    }

    pub fn toggle(self) -> Source {
        match self {
            Source::Youtube => Source::Spotify,
            Source::Spotify => Source::Youtube,
        }
    }

    /// what a link points at; None for plain search text
    pub fn of_link(s: &str) -> Option<Source> {
        let s = s.to_ascii_lowercase();
        if s.contains("spotify.com/") || s.starts_with("spotify:") {
            Some(Source::Spotify)
        } else if s.contains("youtube.com/") || s.contains("youtu.be/") {
            Some(Source::Youtube)
        } else if s.starts_with("http://") || s.starts_with("https://") {
            // other sites yt-dlp knows (SoundCloud, Bandcamp...)
            Some(Source::Youtube)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Mp3,
    Flac,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s.to_ascii_lowercase().as_str() {
            "mp3" => Some(Format::Mp3),
            "flac" => Some(Format::Flac),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
        }
    }

    pub fn toggle(self) -> Format {
        match self {
            Format::Mp3 => Format::Flac,
            Format::Flac => Format::Mp3,
        }
    }
}

pub struct Settings {
    pub source: Source,
    pub format: Format,
    pub dir: PathBuf,
    /// downloads at once
    pub parallel: usize,
    /// cover art in the files
    pub covers: bool,
    /// a playlist or album goes into a folder of its own
    pub subfolders: bool,
    /// equalizer applied to the files
    pub eq: Eq,
    /// the last custom eq, for `e` to come back to
    pub last_custom_eq: Option<Eq>,
}

pub const OPTIONS: &[&str] = &["source", "format", "dir", "parallel", "covers", "subfolders", "eq"];

pub fn default_dir() -> PathBuf {
    dirs::audio_dir().or_else(|| dirs::home_dir().map(|h| h.join("Music"))).unwrap_or_else(|| PathBuf::from("."))
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            source: Source::Youtube,
            format: Format::Mp3,
            dir: default_dir(),
            parallel: 2,
            covers: true,
            subfolders: true,
            eq: Eq::Off,
            last_custom_eq: None,
        }
    }
}

pub fn config_file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("musivimity").join("musivimityrc")
}

pub fn expand_tilde(s: &str) -> PathBuf {
    let s = s.trim();
    if s == "~" {
        return dirs::home_dir().unwrap_or_default();
    }
    match s.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(s),
    }
}

pub fn tilde(p: &Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(r) if r.as_os_str().is_empty() => "~".into(),
        Some(r) => format!("~/{}", r.display()),
        None => p.display().to_string(),
    }
}

impl Settings {
    /// `name=value`, `name` (on), `noname` (off)
    pub fn set(&mut self, word: &str) -> Result<(), String> {
        let (key, val) = match word.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim())),
            None => (word.trim(), None),
        };
        if val.is_none() {
            let (name, on) = match key.strip_prefix("no") {
                Some(n) if ["covers", "subfolders"].contains(&n) => (n, false),
                _ => (key, true),
            };
            return match name {
                "covers" => {
                    self.covers = on;
                    Ok(())
                }
                "subfolders" => {
                    self.subfolders = on;
                    Ok(())
                }
                "" => Ok(()),
                _ if OPTIONS.contains(&name) => Err(format!("{name} needs a value: {name}=...")),
                _ => Err(format!("unknown option: {name}")),
            };
        }
        let v = val.unwrap();
        match key {
            "source" | "src" => self.source = Source::parse(v).ok_or("source: youtube or spotify")?,
            "format" | "fmt" => self.format = Format::parse(v).ok_or("format: mp3 or flac")?,
            "dir" | "path" => {
                if v.is_empty() {
                    return Err("dir: a folder, like ~/Music".into());
                }
                self.dir = expand_tilde(v);
            }
            "parallel" => {
                self.parallel = v.parse::<usize>().map_err(|_| format!("parallel: a number, not {v}"))?.clamp(1, 8)
            }
            "eq" => {
                self.eq = Eq::parse(v)?;
                if matches!(self.eq, Eq::Custom(_)) {
                    self.last_custom_eq = Some(self.eq.clone());
                }
            }
            "covers" | "subfolders" => return Err(format!("{key} is on/off: {key} or no{key}")),
            _ => return Err(format!("unknown option: {key}")),
        }
        Ok(())
    }

    /// `set a=1 b=2`; dir= takes the rest of the line, so folder names can have spaces
    pub fn command_set(&mut self, rest: &str) -> Result<(), String> {
        let mut rest = rest.trim();
        while !rest.is_empty() {
            if rest.starts_with("dir=") || rest.starts_with("path=") {
                return self.set(rest);
            }
            let (w, r) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            self.set(w)?;
            rest = r.trim_start();
        }
        Ok(())
    }

    pub fn load_rc(&mut self) -> Vec<String> {
        let Ok(rc) = std::fs::read_to_string(config_file()) else { return vec![] };
        let mut errs = vec![];
        for (i, line) in rc.lines().enumerate() {
            let line = line.trim().trim_start_matches(':');
            if line.is_empty() || line.starts_with('"') || line.starts_with('#') {
                continue;
            }
            let res = match line.strip_prefix("set ").or_else(|| line.strip_prefix("se ")) {
                Some(rest) => self.command_set(rest),
                None => Err(format!("not a set line: {line}")),
            };
            if let Err(e) = res {
                errs.push(format!("musivimityrc line {}: {e}", i + 1));
            }
        }
        errs
    }

    pub fn summary(&self) -> String {
        format!(
            "source={} format={} eq={} dir={} parallel={}{}{}",
            self.source.name(),
            self.format.name(),
            self.eq.name(),
            tilde(&self.dir),
            self.parallel,
            if self.covers { "" } else { " nocovers" },
            if self.subfolders { "" } else { " nosubfolders" },
        )
    }

    /// musivimityrc with every option, commented, set to the current values
    pub fn to_rc(&self) -> String {
        let onoff = |b: bool, n: &str| if b { n.to_string() } else { format!("no{n}") };
        format!(
            r#"" musivimityrc: options for musivimity, run at startup. :w inside musivimity writes this file
" with the current settings; musivimity --print-config shows it. Lines starting with " are comments.
" On/off options: `set name` is on, `set noname` off.

" where links go when they don't say themselves: youtube or spotify (search text uses this too)
set source={source}
" mp3, or flac. From YouTube, flac is the best audio there is, converted: it can't be truly lossless
set format={format}
" where downloads are saved
set dir={dir}
" how many downloads run at once (1 to 8)
set parallel={parallel}
" cover art in the files
set {covers}
" a playlist or album goes into a folder named after it
set {subfolders}
" an equalizer baked into the files while they're converted (e switches it inside):
"   off       the song as it is
"   spotify   your Spotify equalizer, read from Spotify's settings at each download
"   spotify+bass     the same with +3 dB more bass; spotify+bass=5 for your own amount (0-12)
"   bands     freq:gain in dB, like 60:+6,1000:-2,15000:+3 (lowest a bass shelf, highest a treble shelf)
" It's permanent: the files sound like this on every player and speaker.
set eq={eq}
"#,
            source = self.source.name(),
            format = self.format.name(),
            dir = tilde(&self.dir),
            parallel = self.parallel,
            covers = onoff(self.covers, "covers"),
            subfolders = onoff(self.subfolders, "subfolders"),
            eq = self.eq.name(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let mut s = Settings::default();
        s.command_set("source=spotify format=flac dir=~/My Music/new").unwrap();
        assert_eq!(s.source, Source::Spotify);
        assert_eq!(s.format, Format::Flac);
        assert_eq!(s.dir, dirs::home_dir().unwrap().join("My Music/new"));
        assert!(s.set("format=ogg").is_err());
        s.set("nocovers").unwrap();
        assert!(!s.covers);
        assert!(s.set("bogus").is_err());
        assert!(s.set("dir").is_err());
    }

    #[test]
    fn links() {
        assert_eq!(Source::of_link("https://open.spotify.com/track/abc"), Some(Source::Spotify));
        assert_eq!(Source::of_link("spotify:album:xyz"), Some(Source::Spotify));
        assert_eq!(Source::of_link("https://youtu.be/abc"), Some(Source::Youtube));
        assert_eq!(Source::of_link("https://music.youtube.com/watch?v=x"), Some(Source::Youtube));
        assert_eq!(Source::of_link("daft punk one more time"), None);
    }

    #[test]
    fn template() {
        let mut a = Settings::default();
        a.command_set("source=spotify format=flac parallel=4 nocovers dir=~/x y").unwrap();
        let rc = a.to_rc();
        for opt in OPTIONS {
            assert!(rc.contains(&format!("set {opt}")) || rc.contains(&format!("set no{opt}")), "{opt}");
        }
        let mut b = Settings::default();
        for line in rc.lines().filter_map(|l| l.strip_prefix("set ")) {
            b.command_set(line).unwrap();
        }
        assert_eq!(b.summary(), a.summary());
    }
}
