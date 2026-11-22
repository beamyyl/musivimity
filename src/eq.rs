//! Equalizer baked into the files while they're converted (ffmpeg filters), so downloads sound
//! like your Spotify: `set eq=spotify` reads Spotify's own equalizer settings.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub freq: f32,
    /// dB
    pub gain: f32,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Eq {
    Off,
    /// whatever Spotify's equalizer is set to, read at each download, with this many dB more
    /// on its two bass bands (0: exactly Spotify's)
    Spotify(f32),
    /// `60:+6,1000:-2,15000:+3`: the lowest band is a low shelf, the highest a high shelf
    Custom(Vec<Band>),
}

/// what `spotify+bass` adds to Spotify's bass bands, in dB
pub const DEFAULT_EXTRA_BASS: f32 = 3.0;

/// Spotify's six bands, in the order of its prefs keys
const SPOTIFY_BANDS: [(&str, f32, Kind); 6] = [
    ("low_shelf", 60.0, Kind::LowShelf),
    ("low_peak", 150.0, Kind::Peak),
    ("low_mid_peak", 400.0, Kind::Peak),
    ("high_mid_peak", 1000.0, Kind::Peak),
    ("high_peak", 2400.0, Kind::Peak),
    ("high_shelf", 15000.0, Kind::HighShelf),
];

impl Eq {
    pub fn parse(s: &str) -> Result<Eq, String> {
        let s = s.trim();
        match s {
            "off" | "none" | "flat" => return Ok(Eq::Off),
            "spotify" => return Ok(Eq::Spotify(0.0)),
            "spotify+bass" | "spotify+morebass" => return Ok(Eq::Spotify(DEFAULT_EXTRA_BASS)),
            _ => {}
        }
        // spotify+bass=5: your own amount
        if let Some(n) = s.strip_prefix("spotify+bass=").or_else(|| s.strip_prefix("spotify+bass:")) {
            let n: f32 = n.trim().trim_start_matches('+').trim_end_matches("dB").parse().map_err(|_| format!("eq: spotify+bass=N, N in dB, not {n}"))?;
            if !(0.0..=12.0).contains(&n) {
                return Err("eq: spotify+bass=N takes 0 to 12 dB".into());
            }
            return Ok(Eq::Spotify(n));
        }
        let mut bands = vec![];
        for part in s.split(',').filter(|p| !p.trim().is_empty()) {
            let (f, g) = part.split_once(':').ok_or_else(|| format!("eq: band as freq:gain, like 60:+6, not {part}"))?;
            let freq = parse_freq(f).ok_or_else(|| format!("eq: not a frequency: {f}"))?;
            let gain: f32 = g.trim().trim_start_matches('+').trim_end_matches("dB").parse().map_err(|_| format!("eq: not a gain in dB: {g}"))?;
            if !(20.0..=20000.0).contains(&freq) || !(-24.0..=24.0).contains(&gain) {
                return Err(format!("eq: {part}: frequency 20-20000 Hz, gain -24 to +24 dB"));
            }
            bands.push(Band { freq, gain, kind: Kind::Peak });
        }
        if bands.is_empty() {
            return Err("eq: off, spotify, or bands like 60:+6,1000:-2,15000:+3".into());
        }
        bands.sort_by(|a, b| a.freq.total_cmp(&b.freq));
        let n = bands.len();
        if n > 1 {
            bands[0].kind = Kind::LowShelf;
            bands[n - 1].kind = Kind::HighShelf;
        }
        Ok(Eq::Custom(bands))
    }

    pub fn name(&self) -> String {
        match self {
            Eq::Off => "off".into(),
            Eq::Spotify(x) if *x == 0.0 => "spotify".into(),
            Eq::Spotify(x) if *x == DEFAULT_EXTRA_BASS => "spotify+bass".into(),
            Eq::Spotify(x) => format!("spotify+bass={x}"),
            Eq::Custom(b) => b.iter().map(|b| format!("{}:{:+}", b.freq, b.gain)).collect::<Vec<_>>().join(","),
        }
    }

    /// The bands to apply now; `Ok(None)` when there's nothing to do.
    pub fn bands(&self) -> Result<Option<Vec<Band>>, String> {
        match self {
            Eq::Off => Ok(None),
            Eq::Custom(b) => Ok(Some(b.clone())),
            Eq::Spotify(extra) => Ok(spotify_bands()?.map(|mut bands| {
                // the two bass bands: 60 Hz shelf and 150 Hz
                for b in bands.iter_mut().filter(|b| b.freq <= 150.0) {
                    b.gain += extra;
                }
                bands
            })),
        }
    }
}

fn parse_freq(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.trim_end_matches("hz");
    match s.strip_suffix('k') {
        Some(k) => k.parse::<f32>().ok().map(|v| v * 1000.0),
        None => s.parse().ok(),
    }
}

/// Spotify's prefs files: the Flatpak one and the regular one
fn prefs_files() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let mut out = vec![];
    for base in [home.join(".var/app/com.spotify.Client/config/spotify"), home.join(".config/spotify"), home.join("snap/spotify/current/.config/spotify")] {
        let Ok(rd) = std::fs::read_dir(base.join("Users")) else { continue };
        for e in rd.filter_map(Result::ok) {
            let p = e.path().join("prefs");
            if p.is_file() {
                out.push(p);
            }
        }
    }
    // the most recently used first
    out.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
    out
}

fn spotify_bands() -> Result<Option<Vec<Band>>, String> {
    let files = prefs_files();
    if files.is_empty() {
        return Err("eq=spotify: no Spotify settings found (is Spotify installed and logged in?)".into());
    }
    for f in &files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        if let Some(r) = parse_prefs(&text) {
            return Ok(r);
        }
    }
    Err("eq=spotify: Spotify's equalizer has never been set; set it in Spotify, or give bands: eq=60:+6,...".into())
}

/// Spotify stores each band as a 32-bit number for its -12..+12 dB slider.
/// `None` if the file has no equalizer; `Some(None)` if the equalizer is turned off.
fn parse_prefs(text: &str) -> Option<Option<Vec<Band>>> {
    let get = |key: &str| {
        text.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().trim_matches('"').to_string()))
    };
    let mut bands = vec![];
    for (name, freq, kind) in SPOTIFY_BANDS {
        let raw: i64 = get(&format!("audio.equalizer.{name}_gain_v2")).and_then(|v| v.parse().ok()).unwrap_or(0);
        bands.push(Band { freq, gain: (raw as f32 / i32::MAX as f32 * 12.0).clamp(-12.0, 12.0), kind });
    }
    let any = SPOTIFY_BANDS.iter().any(|(n, ..)| get(&format!("audio.equalizer.{n}_gain_v2")).is_some());
    if !any {
        return None;
    }
    if get("audio.equalizer_v2").as_deref() == Some("false") {
        return Some(None);
    }
    Some(Some(bands))
}

/// The ffmpeg filter chain: turn down first so boosts can't clip, apply the bands, then bring the
/// loudness back to Spotify's level (-14 LUFS) with a limiter on peaks.
pub fn filter(bands: &[Band]) -> String {
    let boost = bands.iter().map(|b| b.gain).fold(0.0f32, f32::max);
    let mut f = vec![format!("volume={:.1}dB", -boost)];
    for b in bands {
        if b.gain.abs() < 0.05 {
            continue;
        }
        f.push(match b.kind {
            Kind::LowShelf => format!("lowshelf=f={}:g={:.1}", b.freq, b.gain),
            Kind::HighShelf => format!("highshelf=f={}:g={:.1}", b.freq, b.gain),
            Kind::Peak => format!("equalizer=f={}:t=q:w=1:g={:.1}", b.freq, b.gain),
        });
    }
    f.push("loudnorm=I=-14:TP=-1:LRA=11".into());
    // loudnorm works at 192 kHz; back to the usual rate
    f.push("aresample=48000".into());
    f.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_prefs() {
        let text = "audio.equalizer.high_shelf_gain_v2=-1628508432\naudio.equalizer.low_mid_peak_gain_v2=-1574821341\n\
            audio.equalizer_v2=true\naudio.equalizer.high_mid_peak_gain_v2=-1771674009\n\
            audio.equalizer.high_peak_gain_v2=-1556925644\naudio.equalizer.low_peak_gain_v2=2147483647\n\
            audio.equalizer.low_shelf_gain_v2=2147483647\n";
        let b = parse_prefs(text).unwrap().unwrap();
        let g: Vec<i32> = b.iter().map(|b| b.gain.round() as i32).collect();
        assert_eq!(g, [12, 12, -9, -10, -9, -9]);
        assert_eq!(b[0].kind, Kind::LowShelf);
        assert_eq!(b[5].kind, Kind::HighShelf);
        let off = text.replace("equalizer_v2=true", "equalizer_v2=false");
        assert_eq!(parse_prefs(&off), Some(None));
        assert_eq!(parse_prefs("audio.normalize_v2=false\n"), None);
    }

    #[test]
    fn custom() {
        let Eq::Custom(b) = Eq::parse("15k:+3, 60:+6,1khz:-2").unwrap() else { panic!() };
        assert_eq!(b.iter().map(|b| b.freq).collect::<Vec<_>>(), [60.0, 1000.0, 15000.0]);
        assert_eq!(b.iter().map(|b| b.kind).collect::<Vec<_>>(), [Kind::LowShelf, Kind::Peak, Kind::HighShelf]);
        assert_eq!(Eq::parse("60:+6,1000:-2").unwrap().name(), "60:+6,1000:-2");
        assert!(Eq::parse("60").is_err());
        assert!(Eq::parse("5:+3").is_err());
        assert_eq!(Eq::parse("spotify"), Ok(Eq::Spotify(0.0)));
        assert_eq!(Eq::parse("spotify+bass"), Ok(Eq::Spotify(3.0)));
        assert_eq!(Eq::parse("spotify+morebass"), Ok(Eq::Spotify(3.0)));
        assert_eq!(Eq::parse("spotify+bass=5"), Ok(Eq::Spotify(5.0)));
        assert!(Eq::parse("spotify+bass=20").is_err());
        for s in ["spotify", "spotify+bass", "spotify+bass=5"] {
            assert_eq!(Eq::parse(s).unwrap().name(), s, "the name reads back the same");
        }
    }

    #[test]
    fn chain() {
        let f = filter(&[
            Band { freq: 60.0, gain: 12.0, kind: Kind::LowShelf },
            Band { freq: 1000.0, gain: -9.0, kind: Kind::Peak },
            Band { freq: 4000.0, gain: 0.0, kind: Kind::Peak },
        ]);
        assert_eq!(f, "volume=-12.0dB,lowshelf=f=60:g=12.0,equalizer=f=1000:t=q:w=1:g=-9.0,loudnorm=I=-14:TP=-1:LRA=11,aresample=48000");
        // no spaces: it goes through yt-dlp's argument splitting
        assert!(!f.contains(' '));
    }
}
