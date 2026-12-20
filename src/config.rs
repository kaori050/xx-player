//! Settings (TOML via Serde) and OS directory paths.
//!
//! The `XX_PLAYER_HOME` environment variable overrides all directories
//! (used for tests and portable mode).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::audio::eq::{BAND_COUNT, Filter, graphic_filters};
use crate::i18n::Lang;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Result<Self> {
        if let Some(home) = std::env::var_os("XX_PLAYER_HOME") {
            let home = PathBuf::from(home);
            return Ok(Self {
                config_dir: home.join("config"),
                data_dir: home.join("data"),
            });
        }
        let dirs = directories::ProjectDirs::from("org", "xx", "XX Player")
            .context("не удалось определить каталоги пользователя")?;
        Ok(Self {
            config_dir: dirs.config_dir().to_path_buf(),
            data_dir: dirs.data_dir().to_path_buf(),
        })
    }

    pub fn ensure(&self) -> Result<()> {
        fs::create_dir_all(&self.config_dir).with_context(|| format!("создание {}", self.config_dir.display()))?;
        fs::create_dir_all(&self.data_dir).with_context(|| format!("создание {}", self.data_dir.display()))?;
        Ok(())
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.toml")
    }
    pub fn session_file(&self) -> PathBuf {
        self.data_dir.join("session.toml")
    }
    pub fn library_db(&self) -> PathBuf {
        self.data_dir.join("library.sqlite3")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    #[default]
    Dsp,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LibraryFilter {
    #[default]
    All,
    Flac,
    HiRes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupMode {
    #[default]
    Normal,
    Mini,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserPreset {
    pub name: String,
    pub gains_db: [f32; BAND_COUNT],
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub gains_db: [f32; BAND_COUNT],
    pub preamp_db: f32,
    pub auto_preamp: bool,
    /// Built-in preset ID or `user:<name>`.
    pub preset: String,
    pub user_presets: Vec<UserPreset>,
    pub parametric: bool,
    pub filters: [Filter; BAND_COUNT],
    pub parametric_preamp: f32,
    pub headphone_profile: Option<String>,
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            gains_db: [0.0; BAND_COUNT],
            preamp_db: 0.0,
            auto_preamp: true,
            preset: "flat".into(),
            user_presets: Vec::new(),
            parametric: false,
            filters: graphic_filters(&[0.0; BAND_COUNT]),
            parametric_preamp: 0.0,
            headphone_profile: None,
        }
    }
}

impl EqSettings {
    fn sanitize(&mut self) {
        for gain in &mut self.gains_db {
            *gain = crate::audio::eq::quantize_gain(*gain);
        }
        self.preamp_db = finite_clamp(self.preamp_db, -24.0, 12.0);
        self.parametric_preamp = finite_clamp(self.parametric_preamp, -24.0, 12.0);
        for filter in &mut self.filters {
            filter.sanitize();
        }
    }
}

fn finite_clamp(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() { value.clamp(min, max) } else { 0.0 }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct DeviceProfile {
    volume: f32,
    eq: EqSettings,
    crossfeed: u8,
}

impl Default for DeviceProfile {
    fn default() -> Self {
        Self {
            volume: 0.20,
            eq: EqSettings::default(),
            crossfeed: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VisualSettings {
    pub bands: usize,
    /// 0 selects Auto; otherwise a manual limit between 5 and 60.
    pub fps: u32,
    pub reduce_motion: bool,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            bands: 24,
            fps: 0,
            reduce_motion: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorScheme {
    #[default]
    Cyan,
    Green,
    Black,
    Pink,
    Red,
    Purple,
    ElectricBlue,
    Mint,
    Amber,
    Tangerine,
    Lime,
}

impl ColorScheme {
    pub const ALL: &'static [Self] = &[
        Self::Cyan,
        Self::Green,
        Self::Black,
        Self::Pink,
        Self::Red,
        Self::Purple,
        Self::ElectricBlue,
        Self::Mint,
        Self::Amber,
        Self::Tangerine,
        Self::Lime,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutStyle {
    Vinyl,
    #[default]
    #[serde(
        alias = "cd_player",
        alias = "studio",
        alias = "crt",
        alias = "album_sleeve",
        alias = "cassette"
    )]
    Hifi,
    Minimal,
    LyricsFocus,
    QueueFocus,
    AlbumBrowser,
    WaveformDeck,
    #[serde(rename = "cassette_deck")]
    Cassette,
}

impl LayoutStyle {
    pub const ALL: &[Self] = &[
        Self::Vinyl,
        Self::Hifi,
        Self::Minimal,
        Self::LyricsFocus,
        Self::QueueFocus,
        Self::AlbumBrowser,
        Self::WaveformDeck,
        Self::Cassette,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Vinyl => "layout_vinyl",
            Self::Hifi => "layout_hifi",
            Self::Minimal => "layout_minimal",
            Self::LyricsFocus => "layout_lyrics_focus",
            Self::QueueFocus => "layout_queue_focus",
            Self::AlbumBrowser => "layout_album_browser",
            Self::WaveformDeck => "layout_waveform_deck",
            Self::Cassette => "layout_cassette",
        }
    }

    pub fn next(self) -> Self {
        let current = Self::ALL.iter().position(|&layout| layout == self).unwrap_or_default();
        Self::ALL[(current + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    #[default]
    Auto,
    Kitty,
    Sixel,
    Iterm2,
    Halfblocks,
    Text,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VinylMotion {
    /// Animate frames where updates do not flicker; otherwise use a static cover and rotating marker.
    #[default]
    Auto,
    Frames,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CassetteMotion {
    Off,
    Reduced,
    #[default]
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlAlignment {
    Left,
    Center,
    Right,
}

impl ControlAlignment {
    pub const ALL: &[Self] = &[Self::Left, Self::Center, Self::Right];
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppearanceSettings {
    pub color: ColorScheme,
    pub layout: LayoutStyle,
    pub playback_alignment: ControlAlignment,
    pub volume_alignment: ControlAlignment,
    pub images: ImageMode,
    pub vinyl_motion: VinylMotion,
    pub cassette_motion: CassetteMotion,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            color: ColorScheme::default(),
            layout: LayoutStyle::default(),
            playback_alignment: ControlAlignment::Left,
            volume_alignment: ControlAlignment::Right,
            images: ImageMode::default(),
            vinyl_motion: VinylMotion::default(),
            cassette_motion: CassetteMotion::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CoverSettings {
    /// Download cover art through MusicBrainz / Cover Art Archive.
    pub online: bool,
    pub cache_limit_mb: u32,
}

impl Default for CoverSettings {
    fn default() -> Self {
        Self {
            online: false,
            cache_limit_mb: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProviderToggles {
    pub musicbrainz: bool,
    pub qobuz: bool,
    pub bandcamp: bool,
    pub hdtracks: bool,
    pub nativedsd: bool,
    pub jamendo: bool,
}

impl Default for ProviderToggles {
    fn default() -> Self {
        Self {
            musicbrainz: true,
            qobuz: true,
            bandcamp: true,
            hdtracks: true,
            nativedsd: true,
            jamendo: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NetworkSettings {
    /// Master network switch (online search, MusicBrainz suggestions, Jamendo).
    pub enabled: bool,
    /// MusicBrainz User-Agent contact (URL or email). Empty uses the project's general address.
    pub contact: String,
    /// Store country (ISO 3166-1 alpha-2).
    pub country: String,
    pub only_confirmed_flac: bool,
    pub providers: ProviderToggles,
    /// The Jamendo key is stored only in user settings or `JAMENDO_CLIENT_ID`.
    pub jamendo_client_id: String,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            contact: String::new(),
            country: "FR".into(),
            only_confirmed_flac: false,
            providers: ProviderToggles::default(),
            jamendo_client_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LibrarySettings {
    pub auto_scan: bool,
    /// Destination for imported files. `None` uses `<first folder>/Imported`.
    pub import_dir: Option<PathBuf>,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            auto_scan: true,
            import_dir: None,
        }
    }
}

pub const CONFIG_VERSION: u32 = 4;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub config_version: u32,
    pub language: Lang,
    pub volume: f32,
    /// CPAL device identifier; `None` selects the default device.
    pub device: Option<String>,
    /// The actual endpoint whose settings are stored at the top level.
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_device: Option<String>,
    /// Inactive endpoints. The empty key holds a legacy system-default profile.
    device_profiles: BTreeMap<String, DeviceProfile>,
    pub wasapi_exclusive: bool,
    pub exclusive_output: bool,
    pub bit_perfect: bool,
    pub dsd_dop: bool,
    pub output_mode: OutputMode,
    pub replaygain: ReplayGainMode,
    pub limiter: bool,
    pub crossfeed: u8,
    pub filter: LibraryFilter,
    pub startup_mode: StartupMode,
    pub eq: EqSettings,
    pub visual: VisualSettings,
    pub appearance: AppearanceSettings,
    pub covers: CoverSettings,
    pub network: NetworkSettings,
    pub library: LibrarySettings,
    /// Action ID → key (`"space"`, `"shift+f"`, `"ctrl+r"`). Missing entries use defaults.
    pub hotkeys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            config_version: CONFIG_VERSION,
            language: Lang::default(),
            volume: 0.8,
            device: None,
            profile_device: None,
            device_profiles: BTreeMap::new(),
            wasapi_exclusive: false,
            exclusive_output: false,
            bit_perfect: false,
            dsd_dop: false,
            output_mode: OutputMode::Dsp,
            replaygain: ReplayGainMode::Off,
            limiter: true,
            crossfeed: 0,
            filter: LibraryFilter::All,
            startup_mode: StartupMode::Normal,
            eq: EqSettings::default(),
            visual: VisualSettings::default(),
            appearance: AppearanceSettings::default(),
            covers: CoverSettings::default(),
            network: NetworkSettings::default(),
            library: LibrarySettings::default(),
            hotkeys: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn loaded_profile_device(&self) -> Option<&str> {
        self.profile_device.as_deref()
    }

    pub fn activate_output_profile(&mut self, endpoint: &str, system_default: bool) {
        let current = self.profile_device.as_deref().or(self.device.as_deref());
        if current == Some(endpoint) {
            self.profile_device = Some(endpoint.to_owned());
            return;
        }
        let previous_key = current.unwrap_or_default().to_owned();
        let next = self.device_profiles.remove(endpoint);
        if next.is_none() && current.is_none() && system_default {
            // Assign the old top-level default settings to the current endpoint on first use.
            self.profile_device = Some(endpoint.to_owned());
            return;
        }
        let next = next
            .or_else(|| system_default.then(|| self.device_profiles.remove("")).flatten())
            .unwrap_or_default();
        let mut previous = DeviceProfile {
            volume: std::mem::replace(&mut self.volume, next.volume),
            eq: std::mem::replace(&mut self.eq, next.eq),
            crossfeed: std::mem::replace(&mut self.crossfeed, next.crossfeed),
        };
        // The preset collection belongs to the player. The applied curve belongs to the output.
        self.eq.user_presets = std::mem::take(&mut previous.eq.user_presets);
        if let Some(name) = self.eq.preset.strip_prefix("user:")
            && !self.eq.user_presets.iter().any(|preset| preset.name == name)
        {
            self.eq.preset = "custom".into();
        }
        self.device_profiles.insert(previous_key, previous);
        self.profile_device = Some(endpoint.to_owned());
    }

    pub fn prefer_exclusive(&self) -> bool {
        if cfg!(windows) {
            self.wasapi_exclusive
        } else {
            self.exclusive_output
        }
    }

    pub fn toggle_exclusive(&mut self) -> bool {
        let prefer = !self.prefer_exclusive();
        if cfg!(windows) {
            self.wasapi_exclusive = prefer;
        } else {
            self.exclusive_output = prefer;
        }
        prefer
    }
    /// Load with recovery: fill in missing settings in older configs with defaults,
    /// discard damaged fields individually, and save an unreadable file as `*.corrupt`.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => return (Self::default(), Some(format!("settings.toml: {e}"))),
        };
        let (mut s, warn) = Self::parse_salvage(&text);
        if warn.is_some() {
            let backup = path.with_extension("toml.corrupt");
            let _ = fs::copy(path, &backup);
        }
        // First launch uses Auto. Preserve manual limits of 5–25 and 35–55.
        if s.config_version < 4 && matches!(s.visual.fps, 30 | 60) {
            s.visual.fps = 0;
        }
        s.sanitize();
        s.config_version = CONFIG_VERSION;
        (s, warn)
    }

    pub fn parse_salvage(text: &str) -> (Self, Option<String>) {
        if let Ok(s) = toml::from_str::<Settings>(text) {
            return (s, None);
        }
        let table = match text.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                return (
                    Self::default(),
                    Some(format!(
                        "settings.toml не читается ({e}); сброшено к значениям по умолчанию"
                    )),
                );
            }
        };
        let mut good = match toml::Table::try_from(Settings::default()) {
            Ok(t) => t,
            Err(_) => return (Self::default(), Some("settings.toml: внутренняя ошибка".into())),
        };
        let mut dropped = Vec::new();
        for (k, v) in table {
            let mut candidate = good.clone();
            // Merge nested tables field by field to preserve neighboring values.
            match (candidate.get_mut(&k), &v) {
                (Some(toml::Value::Table(dst)), toml::Value::Table(src)) => {
                    let mut merged = dst.clone();
                    for (ik, iv) in src {
                        let mut try_t = merged.clone();
                        try_t.insert(ik.clone(), iv.clone());
                        let mut probe = good.clone();
                        probe.insert(k.clone(), toml::Value::Table(try_t.clone()));
                        if toml::Value::Table(probe).try_into::<Settings>().is_ok() {
                            merged = try_t;
                        } else {
                            dropped.push(format!("{k}.{ik}"));
                        }
                    }
                    candidate.insert(k.clone(), toml::Value::Table(merged));
                }
                _ => {
                    candidate.insert(k.clone(), v.clone());
                }
            }
            if toml::Value::Table(candidate.clone()).try_into::<Settings>().is_ok() {
                good = candidate;
            } else {
                dropped.push(k);
            }
        }
        let s = toml::Value::Table(good).try_into::<Settings>().unwrap_or_default();
        (
            s,
            Some(format!(
                "settings.toml: повреждённые поля сброшены: {}",
                dropped.join(", ")
            )),
        )
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        write_atomic(path, text.as_bytes())
    }

    pub fn sanitize(&mut self) {
        self.bit_perfect &= cfg!(windows);
        self.dsd_dop &= cfg!(windows);
        if self.device.as_deref() == Some("") {
            self.device = None;
        }
        self.volume = finite_clamp(self.volume, 0.0, 1.0);
        self.eq.sanitize();
        self.crossfeed = self.crossfeed.min(3);
        for profile in self.device_profiles.values_mut() {
            profile.volume = finite_clamp(profile.volume, 0.0, 1.0);
            profile.eq.sanitize();
            profile.crossfeed = profile.crossfeed.min(3);
        }
        self.visual.bands = self.visual.bands.clamp(4, 64);
        if self.visual.fps != 0 {
            self.visual.fps = self.visual.fps.clamp(5, 60);
        }
        self.covers.cache_limit_mb = self.covers.cache_limit_mb.clamp(10, 5000);
        let c = self.network.country.trim().to_ascii_uppercase();
        self.network.country = if c.len() == 2 && c.chars().all(|x| x.is_ascii_alphabetic()) {
            c
        } else {
            "FR".into()
        };
    }
}

/// Write through a temporary file to prevent a corrupted TOML file on failure.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)
        .with_context(|| format!("запись {}", path.display()))?;
    tmp.persist(path)
        .with_context(|| format!("переименование в {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_writes_leave_existing_temporary_paths_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.toml");
        let neighbor = path.with_extension("tmp");
        fs::write(&neighbor, b"keep").unwrap();
        write_atomic(&path, b"old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read(&neighbor).unwrap(), b"keep");
    }

    #[test]
    fn settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.toml");
        let mut s = Settings {
            volume: 0.33,
            ..Default::default()
        };
        s.eq.gains_db[3] = 4.5;
        s.eq.user_presets.push(UserPreset {
            name: "Мой".into(),
            gains_db: [1.0; BAND_COUNT],
        });
        s.save(&p).unwrap();
        let (l, err) = Settings::load(&p);
        assert!(err.is_none());
        assert_eq!(l, s);
    }

    #[test]
    fn default_language_and_legacy_profiles() {
        for (text, expected) in [
            ("", Lang::En),
            ("language = 'ru'", Lang::Ru),
            ("language = 'en'", Lang::En),
            ("language = 'zh-CN'", Lang::ZhCn),
        ] {
            let (settings, warning) = Settings::parse_salvage(text);
            assert!(warning.is_none());
            assert_eq!(settings.language, expected);
        }
        let (settings, warning) = Settings::parse_salvage("language = 'bad'\nvolume = 0.25");
        assert!(warning.is_some());
        assert_eq!(settings.language, Lang::En);
        assert_eq!(settings.volume, 0.25);
    }

    #[test]
    fn old_stage2_config_gets_new_defaults() {
        let old = "language = \"en\"\nvolume = 0.5\n[eq]\nenabled = false\n";
        let (s, warn) = Settings::parse_salvage(old);
        assert!(warn.is_none());
        assert_eq!(s.language, Lang::En);
        assert!(!s.eq.enabled);
        assert_eq!(s.appearance, AppearanceSettings::default());
        assert_eq!(s.appearance.layout, LayoutStyle::Hifi);
        assert_eq!(s.network.country, "FR");
    }

    #[test]
    fn retired_layout_names_load_as_hi_fi() {
        for layout in ["cd_player", "studio", "crt", "album_sleeve", "cassette"] {
            let text = format!("[appearance]\nlayout = '{layout}'\ncolor = 'pink'");
            let (settings, warning) = Settings::parse_salvage(&text);
            assert!(warning.is_none(), "{layout}: {warning:?}");
            assert_eq!(settings.appearance.layout, LayoutStyle::Hifi);
            assert_eq!(settings.appearance.color, ColorScheme::Pink);
        }
    }

    #[test]
    fn cassette_configuration_roundtrips_without_reusing_legacy_alias() {
        let (mut settings, warning) =
            Settings::parse_salvage("[appearance]\nlayout = 'cassette_deck'\ncassette_motion = 'reduced'");
        assert!(warning.is_none());
        assert_eq!(settings.appearance.layout, LayoutStyle::Cassette);
        assert_eq!(settings.appearance.cassette_motion, CassetteMotion::Reduced);
        for motion in [CassetteMotion::Off, CassetteMotion::Reduced, CassetteMotion::Full] {
            settings.appearance.cassette_motion = motion;
            let serialized = toml::to_string(&settings).unwrap();
            assert!(serialized.contains("cassette_deck"));
            assert_eq!(toml::from_str::<Settings>(&serialized).unwrap(), settings);
        }
    }

    #[test]
    fn partially_broken_config_keeps_good_fields() {
        let text = "volume = 0.4\nlimiter = \"maybe\"\n[appearance]\ncolor = \"green\"\nlayout = \"nonsense\"\n";
        let (s, warn) = Settings::parse_salvage(text);
        let w = warn.unwrap();
        assert!(w.contains("limiter") && w.contains("appearance.layout"), "{w}");
        assert_eq!(s.volume, 0.4);
        assert_eq!(s.appearance.color, ColorScheme::Green);
        assert_eq!(s.appearance.layout, LayoutStyle::Hifi);
    }

    #[test]
    fn broken_settings_fall_back_to_default() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.toml");
        fs::write(&p, "volume = \"громко\"").unwrap();
        let (l, err) = Settings::load(&p);
        assert!(err.is_some());
        assert_eq!(l, Settings::default());
        assert!(dir.path().join("s.toml.corrupt").exists(), "копия повреждённого файла");
        // Not TOML at all.
        fs::write(&p, "\u{0}\u{1}<<<").unwrap();
        let (l, err) = Settings::load(&p);
        assert!(err.is_some() && l == Settings::default());
    }

    #[test]
    fn save_is_atomic_and_roundtrips_new_sections() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.toml");
        let mut s = Settings::default();
        s.appearance.color = ColorScheme::Green;
        s.appearance.layout = LayoutStyle::Vinyl;
        s.network.enabled = true;
        s.hotkeys.insert("next".into(), "ctrl+right".into());
        s.save(&p).unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 1, "временные файлы не остаются: {names:?}");
        let (l, err) = Settings::load(&p);
        assert!(err.is_none());
        assert_eq!(l, s);
    }
}
