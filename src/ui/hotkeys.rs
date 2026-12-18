//! Customizable hotkeys: actions, binding parsing ("shift+f", "ctrl+k", "f5"),
//! and conflict detection. Arrow keys, Enter, Esc, Tab, and Backspace are reserved for navigation.

use std::collections::BTreeMap;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Key positions on the standard Russian keyboard layout. Text fields receive the original characters.
fn qwerty(c: char, shift: bool) -> char {
    if c.is_ascii() {
        return c;
    }
    if c == '№' {
        return '#';
    }
    const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю";
    const EN: &[u8; 33] = b"`qwertyuiop[]asdfghjkl;'zxcvbnm,.";
    const SHIFTED: &[u8; 33] = b"~QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>";
    let lower = c.to_lowercase().next().unwrap_or(c);
    let Some(i) = RU.chars().position(|ch| ch == lower) else {
        return c;
    };
    let row = if shift { SHIFTED } else { EN };
    row[i] as char
}

pub(super) fn command_key(mut k: KeyEvent) -> KeyEvent {
    if let KeyCode::Char(c) = k.code {
        // Windows reports physical Shift independently of the character's case.
        // With Caps Lock, S is unshifted and Shift+S produces a lowercase s.
        let mapped = qwerty(c, k.modifiers.contains(KeyModifiers::SHIFT));
        k.code = KeyCode::Char(mapped.to_lowercase().next().unwrap_or(mapped));
    }
    k
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    PlayPause,
    SeekBack,
    SeekForward,
    VolumeUp,
    VolumeDown,
    Next,
    Prev,
    Search,
    FlacSearch,
    Favorite,
    Lyrics,
    Sleep,
    Diagnostics,
    Visualizer,
    More,
    AddQueue,
    AddPlaylist,
    Delete,
    Export,
    ClearQueue,
    Repeat,
    Shuffle,
    Filter,
    Rescan,
    Eq,
    Mini,
    Settings,
    Help,
    CycleColor,
    CycleLayout,
    Quit,
}

pub const ACTIONS: &[Action] = &[
    Action::PlayPause,
    Action::SeekBack,
    Action::SeekForward,
    Action::VolumeUp,
    Action::VolumeDown,
    Action::Next,
    Action::Prev,
    Action::Search,
    Action::FlacSearch,
    Action::Favorite,
    Action::Lyrics,
    Action::Sleep,
    Action::Diagnostics,
    Action::Visualizer,
    Action::More,
    Action::AddQueue,
    Action::AddPlaylist,
    Action::Delete,
    Action::Export,
    Action::ClearQueue,
    Action::Repeat,
    Action::Shuffle,
    Action::Filter,
    Action::Rescan,
    Action::Eq,
    Action::Mini,
    Action::Settings,
    Action::Help,
    Action::CycleColor,
    Action::CycleLayout,
    Action::Quit,
];

impl Action {
    /// Key used in settings.toml and i18n (`act_<id>`).
    pub fn id(self) -> &'static str {
        match self {
            Action::PlayPause => "play_pause",
            Action::SeekBack => "seek_back",
            Action::SeekForward => "seek_forward",
            Action::VolumeUp => "volume_up",
            Action::VolumeDown => "volume_down",
            Action::Next => "next",
            Action::Prev => "prev",
            Action::Search => "search",
            Action::FlacSearch => "flac_search",
            Action::Favorite => "favorite",
            Action::Lyrics => "lyrics",
            Action::Sleep => "sleep",
            Action::Diagnostics => "diagnostics",
            Action::Visualizer => "visualizer",
            Action::More => "more",
            Action::AddQueue => "add_queue",
            Action::AddPlaylist => "add_playlist",
            Action::Delete => "delete",
            Action::Export => "export",
            Action::ClearQueue => "clear_queue",
            Action::Repeat => "repeat",
            Action::Shuffle => "shuffle",
            Action::Filter => "filter",
            Action::Rescan => "rescan",
            Action::Eq => "eq",
            Action::Mini => "mini",
            Action::Settings => "settings",
            Action::Help => "help",
            Action::CycleColor => "cycle_color",
            Action::CycleLayout => "cycle_layout",
            Action::Quit => "quit",
        }
    }

    pub fn from_id(id: &str) -> Option<Action> {
        ACTIONS.iter().copied().find(|a| a.id() == id)
    }

    pub fn default_spec(self) -> &'static str {
        match self {
            Action::PlayPause => "space",
            Action::SeekBack => "shift+left",
            Action::SeekForward => "shift+right",
            Action::VolumeUp => "+",
            Action::VolumeDown => "-",
            Action::Next => "n",
            Action::Prev => "p",
            Action::Search => "/",
            Action::FlacSearch => "shift+f",
            Action::Favorite => "h",
            Action::Lyrics => "y",
            Action::Sleep => "t",
            Action::Diagnostics => "f3",
            Action::Visualizer => "f4",
            Action::More => "m",
            Action::AddQueue => "a",
            Action::AddPlaylist => "l",
            Action::Delete => "d",
            Action::Export => "x",
            Action::ClearQueue => "shift+c",
            Action::Repeat => "r",
            Action::Shuffle => "z",
            Action::Filter => "f",
            Action::Rescan => "f5",
            Action::Eq => "e",
            Action::Mini => "v",
            Action::Settings => "s",
            Action::Help => "?",
            Action::CycleColor => "c",
            Action::CycleLayout => "o",
            Action::Quit => "q",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeySpec {
    pub code: KeyCode,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl KeySpec {
    /// For letters, consider Shift; for punctuation, use the character itself ("?", "+").
    pub fn from_event(k: &KeyEvent) -> Self {
        let k = command_key(*k);
        let mut shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let code = match k.code {
            KeyCode::Char(c) if !c.is_alphabetic() => {
                shift = false;
                KeyCode::Char(c)
            }
            KeyCode::BackTab => {
                shift = true;
                KeyCode::Tab
            }
            c => c,
        };
        Self {
            code,
            ctrl: k.modifiers.contains(KeyModifiers::CONTROL),
            alt: k.modifiers.contains(KeyModifiers::ALT),
            shift,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase();
        if s.is_empty() {
            return None;
        }
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        let mut parts: Vec<&str> = s.split('+').collect();
        // "+" by itself and "ctrl++".
        let key = if s.ends_with("++") || s == "+" {
            parts.truncate(parts.len().saturating_sub(2));
            "+"
        } else {
            parts.pop()?
        };
        for m in parts {
            match m {
                "ctrl" | "control" => ctrl = true,
                "alt" | "option" => alt = true,
                "shift" => shift = true,
                "" => {}
                _ => return None,
            }
        }
        let code = match key {
            "space" => KeyCode::Char(' '),
            "enter" => KeyCode::Enter,
            "esc" => KeyCode::Esc,
            "tab" => KeyCode::Tab,
            "backspace" => KeyCode::Backspace,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "pgup" | "pageup" => KeyCode::PageUp,
            "pgdn" | "pagedown" => KeyCode::PageDown,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "delete" | "del" => KeyCode::Delete,
            "insert" | "ins" => KeyCode::Insert,
            k if k.len() > 1 && k.starts_with('f') && k[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => {
                KeyCode::F(k[1..].parse().ok()?)
            }
            k if k.chars().count() == 1 => {
                let c = qwerty(k.chars().next()?, shift).to_ascii_lowercase();
                if !c.is_alphabetic() {
                    shift = false;
                }
                KeyCode::Char(c)
            }
            _ => return None,
        };
        Some(Self { code, ctrl, alt, shift })
    }

    pub fn format(&self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("ctrl+");
        }
        if self.alt {
            s.push_str("alt+");
        }
        if self.shift {
            s.push_str("shift+");
        }
        s.push_str(&match self.code {
            KeyCode::Char(' ') => "space".into(),
            KeyCode::Char(c) => c.to_string(),
            KeyCode::Enter => "enter".into(),
            KeyCode::Esc => "esc".into(),
            KeyCode::Tab => "tab".into(),
            KeyCode::Backspace => "backspace".into(),
            KeyCode::Left => "left".into(),
            KeyCode::Right => "right".into(),
            KeyCode::Up => "up".into(),
            KeyCode::Down => "down".into(),
            KeyCode::PageUp => "pgup".into(),
            KeyCode::PageDown => "pgdn".into(),
            KeyCode::Home => "home".into(),
            KeyCode::End => "end".into(),
            KeyCode::Delete => "delete".into(),
            KeyCode::Insert => "insert".into(),
            KeyCode::F(n) => format!("f{n}"),
            _ => "?".into(),
        });
        s
    }

    /// Unmodified navigation keys cannot be assigned to actions.
    pub fn reserved(&self) -> bool {
        !self.ctrl
            && !self.alt
            && !self.shift
            && matches!(
                self.code,
                KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Enter
                    | KeyCode::Esc
                    | KeyCode::Tab
                    | KeyCode::Backspace
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
            )
            || (self.ctrl && self.code == KeyCode::Char('c'))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BindError {
    Invalid,
    Reserved,
    Conflict(Action),
}

#[derive(Debug, Clone)]
pub struct Keymap {
    map: BTreeMap<Action, KeySpec>,
}

impl Keymap {
    /// User bindings override defaults; invalid and conflicting bindings are ignored.
    pub fn from_settings(over: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut km = Self {
            map: ACTIONS
                .iter()
                .map(|a| (*a, KeySpec::parse(a.default_spec()).unwrap()))
                .collect(),
        };
        let mut warnings = Vec::new();
        for (id, spec) in over {
            let Some(a) = Action::from_id(id) else {
                warnings.push(format!("hotkeys.{id}"));
                continue;
            };
            match km.bind(a, spec) {
                Ok(()) => {}
                Err(_) => warnings.push(format!("hotkeys.{id} = {spec}")),
            }
        }
        (km, warnings)
    }

    pub fn spec(&self, a: Action) -> KeySpec {
        self.map[&a]
    }

    pub fn conflict(&self, a: Action, k: &KeySpec) -> Option<Action> {
        self.map.iter().find(|(b, s)| **b != a && *s == k).map(|(b, _)| *b)
    }

    pub fn bind(&mut self, a: Action, spec: &str) -> Result<(), BindError> {
        let k = KeySpec::parse(spec).ok_or(BindError::Invalid)?;
        self.bind_spec(a, k)
    }

    pub fn bind_spec(&mut self, a: Action, k: KeySpec) -> Result<(), BindError> {
        if k.reserved() {
            return Err(BindError::Reserved);
        }
        if let Some(b) = self.conflict(a, &k) {
            return Err(BindError::Conflict(b));
        }
        self.map.insert(a, k);
        Ok(())
    }

    pub fn action_for(&self, ev: &KeyEvent) -> Option<Action> {
        let k = KeySpec::from_event(ev);
        let lookup = |key| {
            self.map
                .iter()
                .find_map(|(&action, &spec)| (spec == key).then_some(action))
        };
        if let Some(action) = lookup(k) {
            return Some(action);
        }
        // Legacy terminals can synthesize Shift for every uppercase letter.
        // Prefer explicit Shift bindings, then allow plain letters in either keyboard layout.
        if k.shift && !k.ctrl && !k.alt && matches!(ev.code, KeyCode::Char(c) if c.is_uppercase()) {
            return lookup(KeySpec { shift: false, ..k });
        }
        // On the Russian layout, the /? key produces period and comma. The terminal
        // may omit Shift. Explicit bindings for these characters take precedence.
        let action = match ev.code {
            KeyCode::Char('.') => Action::Search,
            KeyCode::Char(',') => Action::Help,
            _ => return None,
        };
        (!k.ctrl && !k.alt && Some(self.spec(action)) == KeySpec::parse(action.default_spec())).then_some(action)
    }

    /// Only differences from defaults, for settings.toml.
    pub fn to_settings(&self) -> BTreeMap<String, String> {
        self.map
            .iter()
            .filter(|(a, s)| KeySpec::parse(a.default_spec()).as_ref() != Some(*s))
            .map(|(a, s)| (a.id().to_string(), s.format()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(code: KeyCode, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, m)
    }

    #[test]
    fn defaults_have_no_conflicts() {
        let (km, w) = Keymap::from_settings(&BTreeMap::new());
        assert!(w.is_empty());
        for a in ACTIONS {
            assert_eq!(km.conflict(*a, &km.spec(*a)), None, "{a:?}");
        }
    }

    #[test]
    fn russian_keys_match_qwerty_and_modifiers() {
        let (km, _) = Keymap::from_settings(&BTreeMap::new());
        for (ru, en) in [
            ("ё", "`"),
            ("йцукенгшщзхъ", "qwertyuiop[]"),
            ("фывапролджэ", "asdfghjkl;'"),
            ("ячсмитьбю", "zxcvbnm,."),
            ("ЁХЪЖЭБЮ", "`[];',."),
        ] {
            for (r, e) in ru.chars().zip(en.chars()) {
                for mods in [KeyModifiers::NONE, KeyModifiers::CONTROL, KeyModifiers::ALT] {
                    let rkey = ev(KeyCode::Char(r), mods);
                    let ekey = ev(KeyCode::Char(e), mods);
                    assert_eq!(KeySpec::from_event(&rkey), KeySpec::from_event(&ekey), "{r} / {e}");
                }
            }
        }
        for action in ACTIONS {
            let spec = km.spec(*action);
            if let KeyCode::Char(c) = spec.code
                && c.is_ascii_alphabetic()
            {
                let i = "qwertyuiopasdfghjklzxcvbnm".find(c).unwrap();
                let ru = "йцукенгшщзфывапролдячсмить".chars().nth(i).unwrap();
                let mods = if spec.shift {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                for letter in [c, ru] {
                    // Shift reverses the case when Caps Lock is on.
                    let upper = letter.to_uppercase().next().unwrap();
                    for ch in [letter, upper] {
                        let event = ev(KeyCode::Char(ch), mods);
                        assert_eq!(km.action_for(&event), Some(*action), "{ch} {mods:?}");
                        assert_eq!(KeySpec::from_event(&event), spec);
                    }
                }
            }
        }
        for (r, e) in "ёхъжэбю".chars().zip("~{}:\"<>".chars()) {
            assert_eq!(
                command_key(ev(KeyCode::Char(r), KeyModifiers::SHIFT)).code,
                KeyCode::Char(e)
            );
        }
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('С'), KeyModifiers::SHIFT)),
            Some(Action::ClearQueue)
        );
        assert_eq!(km.action_for(&ev(KeyCode::Char('ю'), KeyModifiers::NONE)), None);
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('.'), KeyModifiers::NONE)),
            Some(Action::Search)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Char(','), KeyModifiers::SHIFT)),
            Some(Action::Help)
        );
    }

    #[test]
    fn uppercase_shortcuts_respect_rebindings_and_modifiers() {
        let (mut km, _) = Keymap::from_settings(&BTreeMap::new());
        for c in ['S', 'Ы'] {
            assert_eq!(
                km.action_for(&ev(KeyCode::Char(c), KeyModifiers::SHIFT)),
                Some(Action::Settings)
            );
        }
        km.bind(Action::Next, "shift+s").unwrap();
        km.bind(Action::Prev, "ctrl+s").unwrap();
        for c in ['S', 'Ы', 's', 'ы'] {
            for (mods, expected) in [
                (KeyModifiers::NONE, Some(Action::Settings)),
                (KeyModifiers::SHIFT, Some(Action::Next)),
                (KeyModifiers::CONTROL, Some(Action::Prev)),
                (KeyModifiers::ALT, None),
            ] {
                assert_eq!(km.action_for(&ev(KeyCode::Char(c), mods)), expected);
            }
        }
    }

    #[test]
    fn russian_bindings_share_conflicts_and_persist_as_qwerty() {
        let (mut km, _) = Keymap::from_settings(&BTreeMap::new());
        assert_eq!(km.bind(Action::Next, "з"), Err(BindError::Conflict(Action::Prev)));
        assert_eq!(km.bind(Action::Next, "ctrl+с"), Err(BindError::Reserved));
        km.bind(Action::Next, "alt+shift+о").unwrap();
        let mods = KeyModifiers::ALT | KeyModifiers::SHIFT;
        for c in ['j', 'о', 'О'] {
            assert_eq!(km.action_for(&ev(KeyCode::Char(c), mods)), Some(Action::Next));
        }
        assert_eq!(km.to_settings()["next"], "alt+shift+j");
        km.bind(Action::Next, ".").unwrap();
        for c in ['.', 'ю'] {
            assert_eq!(
                km.action_for(&ev(KeyCode::Char(c), KeyModifiers::NONE)),
                Some(Action::Next)
            );
        }
        km.bind(Action::Next, "j").unwrap();
        km.bind(Action::Search, "u").unwrap();
        assert_eq!(km.action_for(&ev(KeyCode::Char('.'), KeyModifiers::NONE)), None);
    }

    #[test]
    fn parse_and_match() {
        let (km, _) = Keymap::from_settings(&BTreeMap::new());
        // With Caps Lock, uppercase F without Shift changes the filter.
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('F'), KeyModifiers::SHIFT)),
            Some(Action::FlacSearch)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('F'), KeyModifiers::NONE)),
            Some(Action::Filter)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('f'), KeyModifiers::NONE)),
            Some(Action::Filter)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('?'), KeyModifiers::SHIFT)),
            Some(Action::Help)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Left, KeyModifiers::SHIFT)),
            Some(Action::SeekBack)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::F(5), KeyModifiers::NONE)),
            Some(Action::Rescan)
        );
        for s in ["ctrl+k", "alt+shift+x", "f12", "space", "+", "ctrl++"] {
            assert_eq!(KeySpec::parse(s).unwrap().format(), s, "{s}");
        }
        assert!(KeySpec::parse("hyper+x").is_none());
        assert!(KeySpec::parse("f13").is_none());
    }

    #[test]
    fn conflicts_and_reserved() {
        let (mut km, _) = Keymap::from_settings(&BTreeMap::new());
        assert_eq!(km.bind(Action::Next, "p"), Err(BindError::Conflict(Action::Prev)));
        assert_eq!(km.bind(Action::Next, "enter"), Err(BindError::Reserved));
        assert_eq!(km.bind(Action::Next, "ctrl+c"), Err(BindError::Reserved));
        assert_eq!(km.bind(Action::Next, "bad+key"), Err(BindError::Invalid));
        assert_eq!(km.bind(Action::Next, "ctrl+right"), Ok(()));
        assert_eq!(km.to_settings().get("next").map(String::as_str), Some("ctrl+right"));
        // Settings: ignore a conflict and emit a warning.
        let mut over = BTreeMap::new();
        over.insert("next".to_string(), "q".to_string());
        over.insert("unknown".to_string(), "k".to_string());
        let (km, w) = Keymap::from_settings(&over);
        assert_eq!(w.len(), 2);
        assert_eq!(km.spec(Action::Next).format(), "n");
    }
}
