mod app;
mod eq;
mod jobs;
mod settings;
mod ui;

use std::time::Duration;

use ratatui::crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind},
    execute,
};

use app::App;
use settings::Settings;

const USAGE: &str = "\
musivimity - a vim-like music downloader: YouTube and Spotify, to mp3 or flac

usage: musivimity [options] [LINK | SEARCH]...

  -y, --youtube        searches go to YouTube (the default)
  -s, --spotify        searches go to Spotify
  -f, --format F       mp3 (default) or flac
  -d, --dir DIR        where to save                                    [~/Music]
  -e, --eq EQ          equalizer baked into the files: off, spotify (your Spotify's),
                       spotify+bass (+3 dB more bass; spotify+bass=5 for more), or
                       bands like 60:+6,1000:-2,15000:+3                         [off]
  --OPTION=VALUE       any option, like in musivimityrc (--parallel=4, --nocovers)
  --print-config       print a musivimityrc with every option, set as they are now
  --write-config       save that as ~/.config/musivimity/musivimityrc (if you don't have one yet)
  -h, --help           this help
  -V, --version        version

Links and searches given here are queued as soon as it starts. Links say where they're from;
search words go to the chosen source. Press ? inside for the keys.

YouTube downloads use yt-dlp; Spotify ones use spotdl (uv tool install spotdl), which finds each
song on YouTube and tags it with Spotify's details. Both need ffmpeg.";

fn main() -> anyhow::Result<()> {
    let mut settings = Settings::default();
    let rc_errors = settings.load_rc();
    let mut queue: Vec<String> = vec![];
    let mut config_action = None;

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| anyhow::anyhow!("{name} needs a value"));
        let res = match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("musivimity {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--print-config" | "--write-config" => {
                config_action = Some(a.clone());
                Ok(())
            }
            "-y" | "--youtube" => settings.set("source=youtube"),
            "-s" | "--spotify" => settings.set("source=spotify"),
            "-f" | "--format" => settings.set(&format!("format={}", value(&a)?)),
            "-d" | "--dir" => settings.set(&format!("dir={}", value(&a)?)),
            "-e" | "--eq" => settings.set(&format!("eq={}", value(&a)?)),
            _ => match a.strip_prefix("--") {
                Some(opt) => settings.set(opt),
                None => {
                    queue.push(a.clone());
                    Ok(())
                }
            },
        };
        res.map_err(anyhow::Error::msg)?;
    }

    match config_action.as_deref() {
        Some("--print-config") => {
            print!("{}", settings.to_rc());
            return Ok(());
        }
        Some(_) => {
            let path = settings::config_file();
            if path.exists() {
                anyhow::bail!("{} already exists; :w inside musivimity rewrites it", path.display());
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, settings.to_rc())?;
            println!("wrote {}", path.display());
            return Ok(());
        }
        None => {}
    }

    let mut app = App::new(settings);
    if let Some(e) = rc_errors.first() {
        app.err(e.clone());
    } else if jobs::which("yt-dlp").is_none() {
        app.err("yt-dlp isn't installed: YouTube downloads won't work");
    }
    // each argument is its own download: a quoted search stays one search
    for q in &queue {
        app.add(q);
    }

    let mut terminal = ratatui::init();
    execute!(std::io::stdout(), EnableBracketedPaste)?;
    let res = run(&mut terminal, &mut app);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    res
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> anyhow::Result<()> {
    loop {
        app.poll();
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(150))? {
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind == KeyEventKind::Press => app.on_key(k),
                    Event::Paste(s) => app.on_paste(&s),
                    _ => {}
                }
                if app.quit || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        if app.quit {
            return Ok(());
        }
    }
}
