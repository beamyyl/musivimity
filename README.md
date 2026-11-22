# musivimity

A vim-like music downloader for the terminal. Paste a YouTube or Spotify link (a song, an album or a
playlist) or type a search, choose mp3 or flac, and it downloads into `~/Music` with tags and cover
art. A sibling of [vfm](https://github.com/beamyyl/vfm), vtorrent and vrain.

## Install

```sh
make install                  # ~/.local/bin
sudo make install             # /usr/bin
```

It runs these tools, so install them too:

| Tool | For | Install |
| --- | --- | --- |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | YouTube (and SoundCloud, Bandcamp, and the other sites yt-dlp knows) | your package manager, or `uv tool install yt-dlp` |
| [spotdl](https://github.com/spotDL/spotify-downloader) | Spotify | `uv tool install spotdl` (or `pipx install spotdl`) |
| ffmpeg | converting to mp3 / flac | your package manager |

**How Spotify works:** Spotify doesn't let anyone download its audio. spotdl reads the song details
from Spotify (title, artist, album, cover), finds the same song on YouTube, and downloads it from
there, tagged with Spotify's details. A Spotify account isn't needed.

**YouTube needs a JavaScript runtime.** Without one, yt-dlp still downloads but warns that some
formats may be missing. The clean fix is [deno](https://deno.com) (`curl -fsSL https://deno.land/install.sh | sh`),
or yt-dlp installed with its extras: `uv tool install "yt-dlp[default]"`.

## Usage

```sh
musivimity                                      # open it
musivimity -f flac https://youtu.be/...         # open it and start downloading
musivimity -s "daft punk one more time"         # search Spotify for it
musivimity -d ~/Music/new 'link one' 'link two'
```

Each argument is one download, so quote searches.

### Keys

| Keys | Action |
| --- | --- |
| `i` `a` `o` `/` | type a link or a search; `Enter` downloads it (and you can type the next one) |
| paste | pasting a link anywhere queues it; several links at once queue one each |
| `s` | YouTube / Spotify, for searches. Links always go where they're from |
| `f` | mp3 / flac |
| `e` | equalizer: off / your Spotify one / Spotify + more bass / your own bands (see [Equalizer](#equalizer)) |
| `p` | the folder to save to (`Tab` completes, and it's made if it doesn't exist) |
| `j` `k` `gg` `G` | move |
| `Enter` | open the download's folder |
| `r` | retry |
| `dd` | remove; a running download is stopped |
| `x` | clear finished downloads |
| `:` | commands, below |
| `?` | help |
| `q` `ZZ` | quit; asks first if downloads are running |

### Commands

| Command | Action |
| --- | --- |
| `:add <link or search>` | queue a download |
| `:dir [folder]` | where downloads go (no folder: show it) |
| `:set source=spotify format=flac` | change options (`:set` alone shows them) |
| `:w` | save the settings to `~/.config/musivimity/musivimityrc` |
| `:retry` `:clear` | like `r` and `x` |
| `:q` `:q!` | quit; `:q!` stops running downloads without asking |

## Files

- **Names:** `Artist - Title.mp3`. A playlist or album gets a folder of its own (`set nosubfolders`
  turns that off). Songs already there are skipped.
- **Tags:** title, artist and cover art. From YouTube, the artist is the channel name (YouTube Music's
  "Artist - Topic" channels become just "Artist"). Spotify downloads get Spotify's full details,
  album and track number included.
- **flac:** YouTube's audio is lossy, so flac from YouTube (and from Spotify, which comes from YouTube
  too) is the best audio there is, converted to flac. It's bigger than mp3 but not truly lossless.

## Equalizer

Spotify's equalizer only changes how Spotify plays songs, so downloads sound plain next to it.
musivimity can bake an equalizer into the files while it converts them:

```sh
musivimity --eq=spotify                    # your Spotify equalizer
musivimity --eq=spotify+bass               # the same, with +3 dB more bass
musivimity --eq=spotify+bass=5             # ... or as much more as you like (0 to 12 dB)
musivimity --eq=60:+6,1000:-2,15000:+3     # your own bands: freq:gain in dB
```

Or press `e` inside, or put `set eq=spotify` in musivimityrc. Downloads with an equalizer are marked
`+eq` in the list.

- **`eq=spotify`** reads Spotify's own settings (Flatpak, Snap or regular install) each time you
  queue a download, so changing the curve in Spotify changes new downloads. If Spotify's equalizer
  is switched off, songs download flat and musivimity says so.
- **Your own bands:** the lowest is a bass shelf, the highest a treble shelf, and the ones between
  are peaks. Frequencies can be written `1000`, `1k` or `1kHz`.
- **No distortion:** the volume is turned down by the biggest boost first, then the bands are
  applied, then the song is brought back to Spotify's loudness (-14 LUFS) with a limiter on peaks.
- **It's permanent.** The files sound like this on every player, speaker and pair of headphones. To
  get a song flat again, download it again with `eq=off`. To get the sound on everything you play
  instead, without changing files, use a system equalizer like EasyEffects.

## Settings

`~/.config/musivimity/musivimityrc` holds `set` lines, run at startup:

| Option | Default | Meaning |
| --- | --- | --- |
| `source=youtube` | `youtube` | where searches go: `youtube` or `spotify` |
| `format=mp3` | `mp3` | `mp3` or `flac` |
| `dir=~/Music` | your Music folder | where downloads are saved (may contain spaces) |
| `parallel=2` | `2` | downloads at once (1 to 8) |
| `covers` / `nocovers` | on | cover art in the files |
| `subfolders` / `nosubfolders` | on | a folder for each playlist or album |
| `eq=off` | `off` | `off`, `spotify`, `spotify+bass[=N]`, or bands like `60:+6,1000:-2,15000:+3` |

`musivimity --write-config` writes a commented one with every option (it won't overwrite yours),
`musivimity --print-config` only prints it, and `:w` inside saves your current settings. Command-line
options override the file.
