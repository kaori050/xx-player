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
  <a href="#build-from-source">Build from source</a> ·
  <a href="#donate">♥ Donate</a>
</p>

XX Player indexes your music folders in SQLite and plays files where they are.
It opens in a 90s Hi-Fi layout with a spectrum display and stereo level meters.
Press `O` to cycle through layouts, or `V` to fit the player into a small terminal pane.

The library scans `.aac`, `.aif`, `.aifc`, `.aiff`, `.alac`, `.caf`, `.dff`, `.dsf`, `.flac`, `.m4a`, `.m4b`,
`.mka`, `.mp2`, `.mp3`, `.oga`, `.ogg`, `.opus`, `.wav`, and `.webm` files.
Playback depends on the codec inside the file. Opus plays in Ogg, Matroska, and WebM, and WAV seeking also
works with IMA and Microsoft ADPCM.
Local playback works offline. Network access is off by default.

## Screenshots

**Home** · Browse your library while the 90s Hi-Fi panel shows the current track, cover art, and spectrum.

[![Home screen with the library and the pink Hi-Fi player](images/home.png)](images/home.png)

| All Tracks | Settings |
| :---: | :---: |
| [![Track list with FLAC quality, duration, and the currently playing track](images/all-tracks.png)](images/all-tracks.png) | [![Library, audio, appearance, and visualizer settings in the mint theme](images/settings.png)](images/settings.png) |

**Cassette** · Reference-proportioned pixel-art deck, printed album artwork, moving tape and real-time stereo meters.

[![Cassette deck during playback with embedded artwork](images/cassette.png)](images/cassette.png)

Additional captures: [another album](images/cassette-alternate.png) · [paused](images/cassette-paused.png) ·
[no artwork](images/cassette-no-art.png) · [pink palette](images/cassette-pink.png) ·
[100×30 terminal](images/cassette-small.png) · [Unicode fallback](images/cassette-fallback.png).
These captures replay actual ANSI and Kitty graphics emitted by the release binary in an isolated
pseudoterminal using synthetic audio and original synthetic artwork. They are not mockups or
native-GUI screenshots.

## Quick start

Download the [latest XX Player release](https://github.com/kaori050/xx-player/releases/latest).
The release includes `SHA256SUMS.txt` for all three downloads.

| Platform | Run the packaged build |
| --- | --- |
| Windows x64 | Open `xx-player.exe` or run `.\xx-player.exe` in PowerShell. |
| macOS 11+ (Apple Silicon and Intel) | Extract `xx-player-macOS-universal.zip`. In the **XX Player** folder, open **XX Player.app** in Finder or run `./xx-player` in Terminal. The app has no Apple Developer ID signature or notarization. |
| Linux x86-64 | Extract `xx-player-linux-x86_64.tar.gz`, enter `xx-player-linux-x86_64`, and run `./xx-player`. This binary requires glibc 2.39 or later and `libasound.so.2`. For older systems, [build from source](#linux). |

If you have the source code, [install the build dependencies](#build-from-source) and run
`cargo run --release --locked` from the project root.

1. **Choose a music folder.** On the first screen, press `1` to enter a path, `2` to browse, or `3` to create a folder. Press `Esc` to skip setup or `D` to try the silent demo.
2. **Choose a language.** New profiles start in English. Press `S`, go to **Appearance → Language**, then use `←` or `→` to choose English, Russian, Simplified Chinese, Korean, or Japanese. The names always appear in English. Press `Esc` to return. The player keeps your saved language across updates.
3. **Play an album.** Open **Albums**, choose an album, and double-click a track or press `Enter`. The track list becomes your queue. Press `Space` to pause or resume.

When you quit with `Q`, XX Player saves the queue, playback position, repeat mode, and shuffle setting.
If the saved track is still available, the player loads it **paused** at the saved position.

## Controls

**Click once** to select a row. **Double-click** to perform its `Enter` action.
Use the wheel to move through a list. In Settings, click `‹` or `›` to change a value.
You can also click a tab, select an EQ band, or click the library header to go back one level.
In **Queue**, drag a track to its new row or use `Shift+↑` and `Shift+↓` to move it. Playback
continues from the current position and the new order is saved with the session.

### Windows media controls

Windows can send Play, Pause, Next, and Previous from media keys, headset buttons, and the system
media panel while the terminal is in the background. The panel displays the current track's title,
artist, and available cover. Letter shortcuts such as `N` and `P` work while the terminal has focus.

### Mouse playback controls

The main screen, Lyrics, and mini mode share the same playback controls.

| Control | Mouse action |
| --- | --- |
| `[\|◁]` / `[▷\|]` | Go back or skip to the next track. After three seconds, Back restarts the current track. Click again near the start to go to the previous track. |
| `[  ▶  ]` / `[ \|\| ]` | Start the queue, resume, or pause. |
| Progress bar | Click to seek. Drag to preview a time and release to jump there. Seeking works while paused. |
| Volume | Scroll over the volume controls or the volume value in Settings to adjust by one percentage point. Click the compact slider or its percentage to open the full scale. Click or drag on the scale, or scroll anywhere in the popup. Press `Esc` or click outside to close it. The `[−]` and `[+]` buttons also adjust by one point. |
| `Output` | Click to see the active output and loaded profile. Click a device to switch, or use `↑`/`↓` and `Enter`. `F5` refreshes the list. |

Narrow windows keep the volume buttons and hide the slider. Direct and Bit-perfect modes
show the output mode in place of volume controls. Use your hardware volume control in those modes.

Under **Settings → Appearance**, **Playback button position** moves all three buttons as a group.
**Volume position** moves the volume controls independently. Both settings offer Left, Center,
and Right. If they share a position, the playback buttons sit to the left of the volume controls.
Use the arrow keys or click the arrows next to either setting.

### Browse and play

These shortcuts apply on the main screen. Inside a text field, letters go into the field.

| Key | Action |
| --- | --- |
| `↑` / `↓`, `PgUp` / `PgDn` | Move one row or ten rows |
| `Home` / `End` | Jump to the first or last item |
| `Enter` | Open the selection or play a track |
| `→` | Open a selected group |
| `←`, `Backspace`, `Esc` | Go back |
| `Tab` | Cycle through Library, Info, and Queue on narrow screens |
| `Space` | Pause or resume |
| `N` / `P` | Next or previous track |
| `Shift+←` / `Shift+→` | Seek back or forward five seconds |
| `+` / `-` | Adjust DSP volume by one percentage point |
| `R` / `Z` | Cycle repeat modes (off, all, one) or toggle shuffle |
| `/` | Search the local library. On a track, `Tab` appends it to the queue and keeps search open. `Enter` replaces the queue with that track and starts playback. |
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
| `F4` | Open or close the full-screen visualizer. Use `←`, `→`, or `Tab` to switch views. |
| `V` | Toggle mini mode |
| `C` / `O` | Cycle colors or layouts |
| `S` | Open or close Settings |
| `?` | Show shortcuts and recent messages |
| `Q` | Quit from the main or mini screen |

In Settings, `PgUp` and `PgDn` jump between sections. Under **Controls**, press `Enter` on an action,
then press a new shortcut. During capture, `Backspace` restores the default and `Esc` cancels.
Unmodified navigation keys and `Ctrl+C` are reserved.

On a Russian keyboard layout, use the same physical keys as on QWERTY.
For example, `Ы` opens Settings, `Т` and `З` switch tracks, and `Shift+А` opens Find FLAC.
On Windows, Caps Lock alone keeps `F` on the library filter and `C` on color selection.
Some terminals report uppercase letters as Shift combinations, so turn Caps Lock off there before using `C` or `F`.
On the main screen, `.` and `,` also open local search and help unless you bind them to other commands.
Text fields preserve the letters you type.

## Music library

Use **Settings → Library → Music folders** to index music in place, including subfolders.
XX Player checks your folders at startup even if **Auto-scan (watch folders)** is off.
That setting controls monitoring while the player runs and is on by default.
For libraries with more than 256 tracks, the saved index loads in the background.
Press `F5` on the main screen to rescan manually.

### Import and audio quality

Choose **M → Import file or folder…** to copy music in the background. The default destination
is `Imported` inside your first music folder. You can set **Settings → Library → Import folder**
to a different location or use it before adding a music folder.

- **Folder import** checks only the top level for `.flac`, `.wav`, `.aiff`, `.aif`, `.m4a`, and `.alac` files. To include subfolders or an entire MP3 collection, add a music folder instead.
- **File import** accepts an individual audio file or a [single-file FLAC album's CUE sheet](#single-file-flac-albums-and-cue-sheets). The player copies matching CUE and LRC files alongside newly imported audio and skips existing filenames.
- **The Hi-Res library filter** uses the indexed format. A track qualifies at **24 bits or more** or a sample rate **above 48 kHz**.
- **The import report** checks up to 45 seconds of decoded audio for zero padding and signs of upsampling. It reports Hi-Res when the effective depth (or declared depth if unavailable) exceeds 16 bits or the rate exceeds 48 kHz, provided it detects no upsampling. The report and library filter can therefore disagree.

### Playlists, favorites, and sleep timer

- **Playlists** support M3U and M3U8 import and M3U8 export. Use **Settings → Library → Import M3U/M3U8** to load a UTF-8 playlist of up to 16 MiB. Relative paths resolve from the playlist folder. Missing files, explicit network paths, and remote URLs are skipped.
- **Favorites** shows your starred tracks. `H` uses the selected track in the main list or queue. If no track is selected, it uses the current track, as it does in mini mode, Info, Lyrics, and Diagnostics.
- **Recently played** keeps the last 200 distinct tracks locally. Playing a track again moves it to the top.
- **Sleep timer** pauses playback after 1–1440 minutes. Enter `0` to cancel. The countdown continues while paused and ends when you quit. The computer stays on.

### Single-file FLAC albums and CUE sheets

Place the CUE sheet next to the FLAC file, then press `F5`. The sheet needs one `FILE` entry
and an `INDEX 01` for each track. The scanner first matches the base name in `FILE` against
FLAC files in that folder. If that fails, it looks for a FLAC with the same base name as the CUE sheet.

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
CUE and LRC files can be up to 2 MiB each. Use UTF-8, UTF-16 with a byte order mark, or Windows-1251.

## Audio output

The player shows the source format and the active output format separately.
It requests the track's sample rate when the device supports it. If conversion is necessary,
the output line shows the resampling step. XX Player uses Rubato for sample-rate conversion.

Click **Output** in the playback panel for the device list. You can also use **Settings → Sound → Output device**,
highlight a device with `←` or `→`, and press `Enter` to apply it.

Each audio device remembers its volume, graphic or parametric EQ, selected AutoEQ profile,
and Crossfeed level. **Default device** follows the system output and loads the profile of the
endpoint the audio backend reports. An unconfigured output selected later starts at 20%,
with flat EQ and Crossfeed off.
Saved EQ presets are available on every output. If the current device disconnects, the player
pauses and immediately saves the track position. You can select a new device from **Output** and
press `Space` to resume from that position.

**Gapless playback** is automatic. The player tries to decode about half a second of the next track
in advance. If the next track is ready and can use the current output, it starts immediately after
the last sample of the current track. Silence in the recording remains audible. Reopening the device
for a different format can introduce a short gap.

| Mode | What happens to the audio |
| --- | --- |
| DSP (default) | Player volume, ReplayGain, and the limiter apply according to settings. The manual preamp and optional automatic preamp work only when EQ is enabled. |
| Direct | Bypasses volume, EQ, preamp, ReplayGain, and the limiter. Pause fades and clipping protection remain active. Sample-rate and format conversion can still occur. |
| Bit-perfect (Windows) | Requires a compatible exclusive output and preserves decoded integer PCM values through the handoff to WASAPI. |

In Direct mode, `+` and `-` change the stored DSP volume. In Bit-perfect mode, the player locks volume controls.

### WASAPI Exclusive on Windows

New Windows profiles use **Shared** mode. To try exclusive access, open **Settings → Sound → WASAPI**
and choose **Exclusive**. Lower the volume on your amplifier or headphones first, since output
levels can change.

Exclusive mode bypasses the Windows shared mixer. For example, a compatible device can play a
44.1 kHz recording at 44.1 kHz even if the shared mixer runs at 48 kHz. Other apps cannot use
that output while XX Player holds it. Pausing or stopping releases it.

If the driver refuses exclusive access or the requested format, XX Player tries Shared and reports
the reason. Check the output line for the active mode. DSP and Direct are independent of this setting.

### Bit-perfect on Windows

**Turn down the hardware volume before enabling this mode.** Player volume controls are bypassed.

1. Open **Settings → Sound → Bit-perfect** and press `Enter`. Enabling it pauses the current track.
2. Press `Esc`, then `Space` to resume, or start a track from the library.
3. Look for `Bit-perfect · Exclusive` in the output line. Turn Bit-perfect off to return to the saved WASAPI and output modes.

Supported sources are FLAC, ALAC, and signed integer PCM such as WAV, with a known depth of
16 or 24 bits and one or two channels. The device must support the same sample rate and channel
count with enough valid bits. For example, a 16-bit sample sent to a 24-bit output gets eight
zero bits at the low end.

The player bypasses volume, EQ, ReplayGain, the limiter, resampling, and pause fades.
If exact output is unavailable for the current or next track, playback stops and the player reports
the reason. There is no Shared fallback in this mode. An unexpected buffer underrun also interrupts playback.
XX Player cannot verify what a driver, wireless link, or DAC does after the WASAPI handoff.

### Equalizer

Press `E` to open the equalizer. Select a band with `←` / `→` or click it.

| Key | Action |
| --- | --- |
| `↑` / `↓` | Adjust the selected band by 0.5 dB |
| `PgUp` / `PgDn` | Adjust by 3 dB |
| `0` / `R` | Reset one band or apply the Flat preset |
| `[` / `]` | Adjust the preamp in 0.5 dB steps from −24 to +12 dB |
| `,` / `.` | Previous or next preset |
| `W` / `X` | Save or delete a custom preset |
| `B` / `A` / `L` | Toggle EQ bypass, automatic preamp, or the limiter |
| `M` | Switch between Direct and DSP when Bit-perfect is off |
| `Esc`, `E`, or `Q` | Save and return |
| `F6` | Switch between the graphic and parametric EQ |
| `F7` | Load the next bundled AutoEQ headphone profile |

The parametric EQ supports ten peaking or shelf filters. Use `←` /`→` to select a filter,
`Tab` to select type, frequency, gain, or Q, and `↑` /`↓` to adjust the selected value.
In this mode, press `I` to import an AutoEQ ParametricEQ text file. Bundled profiles are
available for the Sennheiser HD 600, Beyerdynamic DT 770 Pro, and Sony WH-1000XM4.
See [profile sources and licensing](profiles/autoeq/README.md).

**Settings → Sound → Crossfeed** mixes a small amount of low-frequency content between
the left and right channels during stereo DSP playback. Choose Light, Medium, or Strong.

### ASIO, CoreAudio, and ALSA

- **Windows ASIO** is opt-in at build time with `cargo build --release --locked --features asio`.
  The packaged Windows executable uses WASAPI.
  Install the ASIO device driver, the Steinberg SDK, and LLVM/Clang. Set `CPAL_ASIO_DIR` to
  the SDK directory and `LIBCLANG_PATH` to the folder containing `libclang.dll`.
  Select an **ASIO** entry in **Settings → Sound → Output device**, then press Enter.
- **macOS** offers exclusive access through CoreAudio hog mode. Choose **Exclusive** under
  **Settings → Sound → Device access**. The player reports when the device refuses access.
- **Linux** uses direct ALSA hardware output for exclusive access. Select an **ALSA hw** device
  under **Output device** and choose **Exclusive** under **Device access**. Hardware already
  held by PipeWire, PulseAudio, or another app may be busy.

### DSD and DoP

DSF and uncompressed DFF files play as filtered PCM by default. Both formats support mono and
stereo DSD64, DSD128, and DSD256. DST-compressed DFF is outside the supported formats.

On Windows, **Settings → Sound → DSD over PCM (DoP)** sends DSD to a compatible DAC through
WASAPI Exclusive. Turn down the device volume before enabling DoP. The DAC must accept DoP
and the source's corresponding integer PCM carrier rate. DoP bypasses DSP and resampling
and refuses playback when the exact format cannot open.

## Appearance and cover art

Under **Settings → Appearance → Layout**, choose how the main player displays the current track.
Press `O` to cycle through the same options. In a narrow window, the layout appears under **Info**.

| Layout | Display |
| --- | --- |
| 90s Hi-Fi (default) | Segmented clock and stereo meters |
| Vinyl | Spinning record and track details |
| Minimal | Static cover and a short track caption |
| Lyrics Focus | Synced lyrics in the main player while you browse |
| Queue Focus | Library and editable queue side by side. Use `Tab` to switch focus in a wide terminal. |
| Album Browser | Browse album tabs and their tracklists. Use `←` and `→` or click a tab. |
| Waveform Deck | Peak waveform of the current track and the next queue entry. Click or drag on the waveform to seek. |
| Cassette | Retro cassette with the current album cover, playback-synchronized reels and tape winding, counter, spectrum, and stereo meters. Click or drag the counter strip to seek. |

Waveform Deck analyzes the track in the background while its waveform is visible. It reuses the saved
waveform on later opens. The disk cache occupies at most about 273 KiB. In a narrow window, open **Info**
to show the waveform.

The eleven palettes are Cyan (default), Green, Black, Pink, Red, Purple, Electric blue, Mint, Amber,
Tangerine, and Lime. You can also change the language, startup mode, and vinyl animation.

**Cassette** fits its mechanical shell to the available terminal space. Each track uses its own
loaded cover (embedded, folder, manual, or permitted online art); missing or disabled images
use a themed label. The two hubs rotate at different speeds as the tape transfers between
reels, without changing audio. In **Settings → Appearance → Cassette animation**, select
**Full**, **Reduced**, or **Off**. The visualizer's **Reduce motion** setting also freezes the hubs,
while the tape fill and counter still follow playback. On terminals implementing Kitty Unicode
image placeholders (such as Kitty and Ghostty), the deck uses a cached high-resolution procedural
raster at the detected cell aspect ratio; only the moving mechanical tile is retransmitted on
animation frames. Kitty compression is used when supported. Other graphics backends, text art,
and 16-color terminals use a composited Unicode half-block fallback to avoid redraw flicker.
Auto frame rate targets 30 FPS for Cassette; fixed FPS settings are honored.

Under **Settings → Visualizer → Frame rate**, **Auto** is the default. It targets up to 60 FPS
during the demo and active playback on the main, mini, and EQ screens. The target drops to 30 FPS
with **Reduce motion**, during input on the main screen, or when a search or menu covers playback.
The player skips continuous redraws when idle. Fixed caps run from 5 to 60 FPS in steps of 5.
Loading a settings file with `config_version` below 4 converts 30 and 60 FPS to Auto.

Press `F4` for full-screen spectrum, waveform, or track spectrogram views. The spectrogram
analyzes sample windows across the track in a background thread. The vertical axis runs from
low to high frequencies, and the horizontal axis follows track time.

The player looks for a manual cover choice, embedded artwork, then an image in the track folder.
Use a JPEG or PNG named `cover`, `folder`, `front`, `album`, or `albumart`.
You can choose a local cover file up to 16 MiB or a placeholder from `M`. For online artwork, turn on **Network (online search and covers)**
under **Settings → Online search** and **Download covers online** under **Settings → Covers**.
XX Player can then look up releases on MusicBrainz and fetch images from the Cover Art Archive.

### Terminal graphics

Automatic detection checks for Kitty graphics, Sixel, or iTerm2 images. If the terminal does
not respond within two seconds, the player falls back to Unicode half blocks (`▀`).
If artwork flickers or looks distorted, open **Settings → Appearance → Images**
and select **half-blocks**, **text art**, or **off**.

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
Playback shortcuts still work here. Press `F3`, `Esc`, or `Backspace` to return.

| Reading | How to interpret it |
| --- | --- |
| PCM buffer | Decoded audio waiting for output, in percent and milliseconds. Taller windows also show the frame count. This is the audio buffer, separate from the track queue. |
| Short reads | Audio blocks that had fewer samples available than requested. A partial block at the end of a track can also increment this count. |
| Clipping | Blocks where the player clamped at least one sample outside the range −1 to +1. Bit-perfect mode skips this check. |
| Player load | Process CPU, actual FPS, and mean time to process and draw a frame. 100% CPU represents one logical core. |
| Before opening | A snapshot of the preceding screen, useful for checking visualizer load. CPU readings update once per second. |
| Cover cache | Memory use, hits, and misses. Identical covers share a decoded image. The cache holds up to 64 images or 32 MiB and evicts the least recently used first. |

**Settings → Covers** controls the disk cache limit. Clearing the cache also clears decoded images in memory.

## Find FLAC

Press `Shift+F` to open **Find FLAC**. If the current track is in the library, the panel searches for it immediately.
Press `Ctrl+U` to clear the field. After you type, search starts after a 350 ms pause.
With networking off, you can still search local music on the **Tracks** tab and generate store
links on the first page of **Compilations & albums**. Opening an external link launches your browser.

Enable network requests under **Settings → Online search**. You can choose providers,
set a contact for the MusicBrainz user agent, change the store country (default `FR`),
and enter a Jamendo client ID. MusicBrainz requests are spaced at least 1.1 seconds apart.

On **Compilations & albums**, releases that contain the requested artist and track rank above
other albums and compilations. Store links appear last. Individual tracks appear on **Tracks**.
Within a group, results favor confirmed FLAC, then higher bit depth, sample rate, and match score.
Strict quality filters exclude unknown values. For local tracks, **confirmed FLAC** requires
an import verification result for that file in the current session.

| Key | Action |
| --- | --- |
| `Tab` | Switch between Compilations & albums and Tracks |
| `↑` / `↓` | Select a result |
| `PgUp` / `PgDn` | Request the previous or next results page |
| `Enter` | Open the selection, or run the search and highlight the best match if nothing is selected |
| `Ctrl+F` | Show only confirmed FLAC results |
| `Ctrl+B` / `Ctrl+R` | Toggle the 24-bit or 96 kHz minimum |
| `Ctrl+P` | Cycle through all, free (including local files), and paid (including store links and unknown prices) |
| `Ctrl+L` | Filter results by country or show any country. The store region stays as set in Settings. |
| `Ctrl+T` | Open or close a selected MusicBrainz release's track list |
| `Ctrl+Y` / `Ctrl+K` | Copy a link or the search query |
| `Ctrl+O` | Open Qobuz for the configured store region |
| `Esc` | Go back or close the panel |

Opening a local result replaces the queue with that one track and starts playback.
On **Tracks**, a confirmed Jamendo offer with download permission opens the FLAC link.
MusicBrainz releases open their release pages. Bandcamp and NativeDSD open store searches.
Qobuz opens a search for `FR` and `DE`. For other Qobuz regions and for HDtracks,
the player opens the catalog. Press `Ctrl+K` to copy the query and paste it into the store.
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
| `--mini` | Start in mini mode if at least one music folder is configured. Otherwise, show the folder setup screen. |
| `--demo` | Show the silent visualizer demo without replacing the queue |
| `--gen-test-media <folder>` | Generate sample FLAC files at 44.1, 48, and 96 kHz, artwork, a WAV, and a deliberately damaged test file |
| `--check-playback <file>...` | Test playback, pause, and seeking on the first file. A second file adds a track-change check. Additional files are ignored. Returns a nonzero exit code on failure. |
| `--list-devices` | List audio output devices |
| `--licenses` | Display the license for the bundled AutoEQ profiles |
| `-h` / `--help` | Print help |
| `-V` / `--version` | Print the version |

To try the player without a music collection, generate a test folder and select it on first launch.

```sh
cargo run --release --locked -- --gen-test-media ./xx-test-media
cargo run --release --locked
```

### Settings and data

XX Player stores `settings.toml` in the platform configuration directory and `library.sqlite3`
in its data directory. The player writes the queue to `session.toml` and updates the playback
position in `session.position.toml` while the queue stays the same. Both session files are
written atomically in the background. Existing `session.toml` files are loaded automatically.
Missing settings receive defaults, and the player can recover individual invalid fields.

| Environment variable | Effect |
| --- | --- |
| `XX_PLAYER_HOME` | Use `config/` and `data/` under the specified folder. Useful for portable installs or a fresh test profile. |
| `XX_PLAYER_OUTPUT` | `null` runs the audio pipeline silently, `none` simulates a missing device, and `cpal` selects normal platform output. |
| `XX_PLAYER_COLORS=16` | Force the 16-color palette |
| `XX_PLAYER_NO_GRAPHICS_QUERY=1` | Skip the terminal graphics probe and use half blocks in Auto mode |
| `JAMENDO_CLIENT_ID` | Supply a Jamendo client ID when the corresponding setting is empty |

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

## Donate

If you enjoy XX Player, you can support development through [PayPal](https://paypal.me/OleksiiAvetysian) or crypto.

### Crypto

**ETH and all tokens on EVM-compatible networks** are welcome at this address.

```text
0xe7da9291f43521AD40549A4d19cF6e4ca6AbC598
```

Check the network, token, and recipient address in your wallet before sending.
