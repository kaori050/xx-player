<p align="center">
  <img src="images/logo.png" alt="XX Player logo" width="152" height="152">
</p>

<h1 align="center">XX Player</h1>

<p align="center">
  A terminal music player for Windows, macOS, and Linux.<br>
  Browse local albums, play gapless sets, and follow synced lyrics.
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#controls">Controls</a> ·
  <a href="#audio-output">Audio output</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

XX Player indexes your music folders in SQLite and plays files where they are.
It opens in a 90s Hi-Fi layout with a spectrum display and stereo level meters.
Press `O` to switch to Vinyl or Minimal, or `V` to fit the player into a small terminal pane.

The library supports FLAC, WAV, MP3, Ogg, ALAC, AIFF, and CAF.
Local playback works offline. Network access is off by default.

## Screenshots

**Home** · Browse your library while the 90s Hi-Fi panel shows the current track, cover art, and spectrum.

[![Home screen with the library and the pink Hi-Fi player](images/home.png)](images/home.png)

| All Tracks | Settings |
| :---: | :---: |
| [![Track list with FLAC quality, duration, and the currently playing track](images/all-tracks.png)](images/all-tracks.png) | [![Library, audio, appearance, and visualizer settings in the mint theme](images/settings.png)](images/settings.png) |

## Quick start

| Platform | Run a packaged build |
| --- | --- |
| Windows | Open `xx-player.exe` or run `.\xx-player.exe` in PowerShell. |
| macOS | Extract the archive and open **XX Player.app** in Finder. It launches the player in Terminal. You can also run `./xx-player` from the extracted folder. |
| Linux | Run `./xx-player` in a terminal. |

If you have the source code, [install the build dependencies](#build-from-source) and run
`cargo run --release --locked` from the project root.

1. **Choose a music folder.** On the first screen, press `1` to enter a path, `2` to browse, or `3` to create a folder. Press `Esc` to skip setup or `D` to try the silent demo.
2. **Choose a language.** New profiles start in English. Press `S`, go to **Appearance → Language**, then use `←` or `→` to choose English, Russian, Simplified Chinese, Korean, or Japanese. The names always appear in English. Press `Esc` to return. The player keeps your saved language across updates.
3. **Play an album.** Open **Albums**, choose an album, and double-click a track or press `Enter`. The track list becomes your queue. Press `Space` to pause or resume.

When you quit with `Q`, XX Player saves the queue, playback position, repeat mode, and shuffle setting.
The next session opens **paused** at the saved position.

## Controls

**Click once** to select a row. **Double-click** to perform its `Enter` action.
Use the wheel to move through a list. In Settings, click `‹` or `›` to change a value.
You can also click a tab, select an EQ band, or click the library header to go back one level.

### Browse and play

| Key | Action |
| --- | --- |
| `↑` / `↓`, `PgUp` / `PgDn` | Move one row or one page |
| `Home` / `End` | Jump to the first or last item |
| `Enter` | Open the selection or play a track |
| `→` | Open a selected group |
| `←`, `Backspace`, `Esc` | Go back |
| `Tab` | Cycle through Library, Info, and Queue on narrow screens |
| `Space` | Pause or resume |
| `N` / `P` | Next or previous track |
| `Shift+←` / `Shift+→` | Seek back or forward five seconds |
| `+` / `-` | Adjust the player volume |
| `R` / `Z` | Cycle repeat modes (off, all, one) or toggle shuffle |
| `/` | Search the local library. Press `Tab` on a track to queue it and keep searching. |
| `Shift+F` | Open [Find FLAC](#find-flac) |
| `A` / `L` | Add the selection to the queue or a playlist |
| `D` | Remove a queue or playlist entry, or delete a selected playlist |
| `X` | Export a playlist as M3U8 |
| `Shift+C` | Clear the queue and stop playback |
| `F` / `F5` | Cycle through All, FLAC, and Hi-Res, or rescan music folders |
| `H` | Add or remove a favorite |
| `Y` | Show or hide synced lyrics |
| `T` | Set or cancel the sleep timer |

### Screens and settings

| Key | Action |
| --- | --- |
| `M` | Open More for imports, cover art, diagnostics, and other actions |
| `E` | Open the 10-band equalizer |
| `F3` | Open or close diagnostics |
| `V` | Toggle mini mode |
| `C` / `O` | Cycle colors or layouts |
| `S` | Open or close Settings |
| `?` | Show shortcuts and recent messages |
| `Q` | Quit from the main or mini screen |

Remap shortcuts under **Settings → Controls**. Navigation keys are reserved.
On a Russian keyboard layout, use the same physical keys as on QWERTY.
For example, `Ы` opens Settings, `Т` and `З` switch tracks, and `Shift+А` opens Find FLAC.
On the main screen, `.` and `,` also open local search and help unless you bind them to other commands.
Text fields preserve the letters you type.

## Music library

Use **Settings → Library** to add folders, choose an import destination, or toggle folder monitoring.
XX Player checks your folders at startup. For libraries with more than 256 tracks, it loads the saved
index in the background so you can use the interface immediately. Press `F5` to rescan manually.

- **Import** from the `M` menu checks audio files and copies them into the import folder in the background. Adding a library folder leaves the files in place.
- **Hi-Res** filters the library by bit depth or sample rate (over 16 bits or above 48 kHz). The import check also examines decoded samples for zero padding and signs of upsampling. A filename alone never determines quality.
- **Playlists** support M3U and M3U8 import and M3U8 export.
- **Favorites** shows your starred tracks. `H` acts on the selected track in a list and on the current track in mini mode or the lyrics view.
- **Recently played** keeps the last 200 distinct tracks locally. Playing a track again moves it to the top.
- **Sleep timer** pauses playback after 1–1440 minutes. Enter `0` to cancel. The countdown continues while paused and ends when you quit. The computer stays on.

### Single-file FLAC albums and CUE sheets

Place the CUE sheet next to the FLAC file, then press `F5`. A matching filename works,
as does a differently named sheet that points to the FLAC with a `FILE` entry.

```text
Live Set/
├── Live Set.flac
├── Live Set.cue
├── Live Set.lrc
└── cover.jpg
```

XX Player reads the track numbers, titles, performers, and `INDEX 01` timestamps at 75 frames per second.
Each song appears separately in the library. The original FLAC stays intact.
You can also import the CUE sheet from `M`. Exported M3U8 playlists store track boundaries in
`#XX-CUE` comments. Other players may play the entire file.

### Synced lyrics

For `Song.flac`, save `Song.lrc` in the same folder. Press `Y` during playback.
The highlight follows the playback position, including after a seek.

```text
[00:12.50]First line
[00:16.25]Second line
```

For a CUE album, use `Live Set.lrc` for timestamps measured from the start of the album.
A per-track file such as `Live Set.02.lrc` takes priority and starts its clock at the beginning of track 2.
CUE and LRC files can use UTF-8, UTF-16 with a byte order mark, or Windows-1251.

## Audio output

The player shows the source format and the active output format separately.
It requests the track's sample rate when the device supports it. If conversion is necessary,
the output line shows the resampling step. XX Player uses Rubato for sample-rate conversion.

**Gapless playback** is automatic. The player decodes about half a second of the next track
in advance. With compatible output settings, the next track starts immediately after the last
sample of the current one. Silence in the recording remains audible. Reopening a device at
a different sample rate can introduce a short gap.

| Mode | What happens to the audio |
| --- | --- |
| DSP | Player volume, EQ, ReplayGain, preamp, and limiter settings apply. |
| Direct | Bypasses player volume and DSP. Sample-rate and format conversion can still occur. |
| Bit-perfect (Windows) | Requires a compatible exclusive output and preserves decoded integer PCM values through the handoff to WASAPI. |

### WASAPI Exclusive on Windows

On Windows, XX Player starts in **Shared** mode. To try exclusive access, open **Settings → Sound → WASAPI**
and choose **Exclusive**. Lower the volume on your amplifier or headphones first, since output
levels can change.

Exclusive mode bypasses the Windows shared mixer. For example, a compatible device can play a
44.1 kHz recording at 44.1 kHz even if the shared mixer runs at 48 kHz. Other apps cannot use
that output while XX Player holds it. Pausing or stopping releases it.

If the driver refuses exclusive access or the requested format, XX Player tries Shared and reports
the reason. Check the output line for the active mode. DSP and Direct are independent of this setting.

### Bit-perfect on Windows

**Turn down the hardware volume before enabling this mode.** Player volume controls are bypassed.

1. Open **Settings → Sound → Bit-perfect** and press `Enter`. Playback pauses.
2. Press `Esc`, then `Space` to resume.
3. Look for `Bit-perfect · Exclusive` in the output line. Turn Bit-perfect off to restore the previous WASAPI and DSP settings.

Supported sources are FLAC, ALAC, and signed integer PCM such as WAV, with a known depth of
16 or 24 bits and one or two channels. The device must support the same sample rate and channel
count with enough valid bits. For example, a 16-bit sample sent to a 24-bit output gets eight
zero bits at the low end.

The player bypasses volume, EQ, ReplayGain, the limiter, resampling, and pause fades.
If exact output is unavailable, playback reports the reason and stops instead of falling back to Shared.
This also applies to the next queued track. XX Player cannot verify what a driver, wireless link, or DAC does after that.

### Equalizer

Press `E` to open the equalizer. Select a band with `←` / `→` or click it.

| Key | Action |
| --- | --- |
| `↑` / `↓` | Adjust the selected band by 0.5 dB |
| `PgUp` / `PgDn` | Adjust by 3 dB |
| `0` / `R` | Reset one band or apply the Flat preset |
| `[` / `]` | Adjust the preamp |
| `,` / `.` | Previous or next preset |
| `W` / `X` | Save or delete a custom preset |
| `B` / `A` / `L` | Toggle EQ bypass, automatic preamp, or the limiter |
| `M` | Switch between Direct and DSP |
| `Esc` | Save and return |

## Appearance and cover art

Under **Settings → Appearance**, choose **90s Hi-Fi** (default), **Vinyl**, or **Minimal**.
The eleven palettes are Cyan, Green, Black, Pink, Red, Purple, Electric blue, Mint, Amber,
Tangerine, and Lime. You can also change the language, startup mode, and vinyl animation.

In **Settings → Visualizer**, Auto allows up to 60 FPS during animated playback and up to
30 FPS during navigation or with reduced motion. The player skips continuous redraws when idle.
You can set a fixed cap from 5 to 60 FPS. Older configurations migrate 30 and 60 FPS to Auto once.

The player looks for a manual cover choice, embedded artwork, then an image in the track folder.
Use a JPEG or PNG named `cover`, `folder`, `front`, `album`, or `albumart`.
You can choose a file or a placeholder from `M`. For online artwork, enable networking and online covers.
XX Player can then look up releases on MusicBrainz and fetch images from the Cover Art Archive.

### Terminal graphics

Automatic detection checks for Kitty graphics, Sixel, or iTerm2 images. If the terminal does
not respond within two seconds, the player falls back to Unicode half blocks (`▀`).
If artwork flickers or looks distorted, select **Half blocks**, **Text**, or **Off**.

| Terminal | Graphics to try |
| --- | --- |
| Ghostty, Kitty | Kitty graphics |
| iTerm2 | iTerm2 images or Sixel |
| WezTerm | Kitty graphics, iTerm2 images, or Sixel |
| Windows Terminal 1.22 or later, foot | Sixel |
| Konsole | Sixel or Kitty graphics, depending on the build |
| GNOME Terminal, Ptyxis | Sixel if enabled in the build, otherwise half blocks |
| Terminal.app, Alacritty, classic Windows console | Half blocks |
| tmux, screen | Half blocks unless graphics passthrough is configured |

The project previously tested Ghostty and Terminal.app on macOS, plus a pseudo-terminal
with graphics detection disabled or unanswered. Other entries are suggestions and can vary by version.
Mouse controls require a terminal that forwards mouse events.

## Diagnostics

Press `F3` from the main or mini screen, or choose **Diagnostics** from `M`.
Playback shortcuts still work here. Press `F3` or `Esc` to return.

| Reading | How to interpret it |
| --- | --- |
| PCM buffer | Decoded audio waiting for output, in percent, milliseconds, and frames. This measures the player's queue. It switches to the next buffer during a gapless transition. |
| Short reads | Audio blocks that had fewer samples available than requested. A partial block at the end of a track can also increment this count. |
| Clipping | Blocks in which the player detected clipping. |
| Player load | Process CPU, actual FPS, and mean time to process and draw a frame. 100% CPU represents one logical core. |
| Before opening | A snapshot of the preceding screen, useful for checking visualizer load. CPU readings update once per second. |
| Cover cache | Memory use, hits, and misses. Identical covers share a decoded image. The cache holds up to 64 images or 32 MiB and evicts the least recently used first. |

**Settings → Covers** controls the disk cache limit. Clearing the cache also clears decoded images in memory.

## Find FLAC

Press `Shift+F` and type an artist or track. Search starts after a 350 ms pause.
With networking off, the panel can still find local music and generate store search links.
Opening an external link launches your browser.

Enable network requests under **Settings → Online search**. You can choose providers,
set a contact for the MusicBrainz user agent, change the store country (default `FR`),
and enter a Jamendo client ID. MusicBrainz requests are spaced at least 1.1 seconds apart.

Albums and compilations that contain the requested artist and track appear ahead of other
releases, individual tracks, and store links. Within a group, confirmed FLAC availability,
bit depth, sample rate, and match strength affect ranking. Separate editions stay separate.

| Key | Action |
| --- | --- |
| `Tab` | Switch between Compilations & albums and Tracks |
| `↑` / `↓` | Select a result |
| `Enter` | Open the selection, or run the search and highlight the best match if nothing is selected |
| `Ctrl+F` | Show only confirmed FLAC results |
| `Ctrl+B` / `Ctrl+R` | Toggle the 24-bit or 96 kHz minimum |
| `Ctrl+P` | Cycle through all, free, and paid offers |
| `Ctrl+L` | Cycle through country filters |
| `Ctrl+T` | Show or hide the release track list |
| `Ctrl+Y` / `Ctrl+K` | Copy a link or the search query |
| `Ctrl+O` | Search Qobuz |
| `Esc` | Go back or close the panel |

A local result plays in XX Player. A confirmed Jamendo offer with download permission opens
the FLAC link. A MusicBrainz release opens its release page. Qobuz, Bandcamp, and NativeDSD
links open store searches. For HDtracks, the player opens the catalog and shows the query to copy.
External links must use HTTPS and a supported host.

## Build from source

Install [stable Rust](https://rustup.rs/) with Cargo. The project uses Rust 2024 and includes
`Cargo.lock`. SQLite is bundled and TLS uses rustls.

### Windows

Use the MSVC Rust toolchain and Visual Studio Build Tools with **Desktop development with C++**
and the Windows SDK. Windows on ARM64 also needs the C++ Clang tools for `ring`.
The build embeds `images/logo.ico` into the executable. File Explorer displays this icon.
The terminal application controls its own window and tab icons.

```powershell
cargo build --release --locked
.\target\release\xx-player.exe
```

### macOS

Install the Xcode Command Line Tools for the compiler, linker, and CoreAudio SDK.
The same commands work on Apple Silicon and Intel Macs.

```sh
xcode-select --install
cargo build --release --locked
./target/release/xx-player
```

To package the executable as a Finder app with the XX Player icon, run the following from
the project root with Python 3.11 or later. The archive uses the architectures present in
the supplied executable.

```sh
python3 scripts/package_macos.py target/release/xx-player dist/xx-player-macOS.zip
```

The local macOS package has no Apple Developer ID signature or notarization.
macOS may display a warning when you open it.

### Linux

Install the ALSA development files, a C compiler, and `pkg-config`.

| Distribution | Command |
| --- | --- |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install build-essential pkg-config libasound2-dev` |
| Fedora, RHEL, Nobara | `sudo dnf install gcc pkgconf-pkg-config alsa-lib-devel` |
| Arch, CachyOS, EndeavourOS, Manjaro | `sudo pacman -S --needed base-devel pkgconf alsa-lib` |
| openSUSE | `sudo zypper install gcc pkg-config alsa-devel` |
| Alpine | `apk add build-base pkgconf alsa-lib-dev` |
| Void | `sudo xbps-install base-devel pkg-config alsa-lib-devel` |

```sh
cargo build --release --locked
./target/release/xx-player
```

If the default ALSA device is missing or busy on a PipeWire system, check whether your
distribution's ALSA bridge is installed. Common package names are `pipewire-alsa` and `pipewire-audio`.

## Command-line reference

| Option | Purpose |
| --- | --- |
| `--mini` | Start in mini mode |
| `--demo` | Show the silent visualizer demo without replacing the queue |
| `--gen-test-media <folder>` | Generate sample FLAC files at 44.1, 48, and 96 kHz, artwork, a WAV, and a deliberately damaged test file |
| `--check-playback <file>...` | Test playback, pause, seeking, and track changes without the UI. Returns a nonzero exit code on failure. |
| `--list-devices` | List audio output devices |
| `-h` / `--help` | Print help |
| `-V` / `--version` | Print the version |

To try the player without a music collection, generate a test folder and select it on first launch.

```sh
cargo run --release --locked -- --gen-test-media ./xx-test-media
cargo run --release --locked
```

### Settings and data

XX Player stores `settings.toml` in the platform configuration directory and `library.sqlite3`
and `session.toml` in its data directory. Settings are written atomically. Missing options
receive defaults, and the player can recover individual invalid fields.

| Environment variable | Effect |
| --- | --- |
| `XX_PLAYER_HOME` | Use `config/` and `data/` under the specified folder. Useful for portable installs or a fresh test profile. |
| `XX_PLAYER_OUTPUT` | `null` runs the audio pipeline silently, `none` simulates a missing device, and `cpal` selects normal platform output. |
| `XX_PLAYER_COLORS=16` | Force the 16-color palette |
| `XX_PLAYER_NO_GRAPHICS_QUERY=1` | Skip the terminal graphics probe and use half blocks in Auto mode |
| `JAMENDO_CLIENT_ID` | Supply a Jamendo client ID for online search |

## Development checks

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The default tests use virtual audio output and need no network connection.
Run the large-library startup benchmark or the optional live MusicBrainz and Cover Art Archive check separately.

```sh
cargo test --locked large_library_startup -- --ignored --nocapture
cargo test --locked live_ -- --ignored
```

On Linux and macOS, `tests/pty_acceptance.py` exercises the terminal UI with FFmpeg and
a real output device. Use a fresh scratch directory for its temporary library and profile.

```sh
scratch=$(mktemp -d)
./target/release/xx-player --gen-test-media "$scratch/media"
python3 tests/pty_acceptance.py "$scratch" ./target/release/xx-player "$scratch/media"
```

The CI workflow runs formatting, Clippy, tests, release builds, and a virtual playback check
on Ubuntu, macOS, and Windows. See `.github/workflows/ci.yml` for the workflow and `PROGRESS.md`
for earlier test results and limitations.
