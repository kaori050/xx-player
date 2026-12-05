//! Переназначаемые горячие клавиши: действия, разбор описания («shift+f», «ctrl+k», «f5»),
//! проверка конфликтов. Стрелки, Enter, Esc, Tab и Backspace зарезервированы для навигации.

use std::collections::BTreeMap;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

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
    /// Ключ в settings.toml и в i18n (`act_<id>`).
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
    /// Нормализация события: заглавная буква = shift + строчная; для прочих символов
    /// shift не учитывается (терминалы присылают его по-разному для «?», «+»).
    pub fn from_event(k: &KeyEvent) -> Self {
        let mut shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let code = match k.code {
            KeyCode::Char(c) if c.is_alphabetic() => {
                if c.is_uppercase() {
                    shift = true;
                }
                KeyCode::Char(c.to_lowercase().next().unwrap_or(c))
            }
            KeyCode::Char(c) => {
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
        // «+» сама по себе и «ctrl++».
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
                let c = k.chars().next()?;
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

    /// Клавиши навигации без модификаторов нельзя назначать действиям.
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
    /// Пользовательские назначения поверх стандартных; неверные и конфликтующие игнорируются.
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
        self.map.iter().find(|(_, s)| **s == k).map(|(a, _)| *a)
    }

    /// Только отличия от стандартных — для settings.toml.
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
    fn parse_and_match() {
        let (km, _) = Keymap::from_settings(&BTreeMap::new());
        // Shift+F приходит как 'F' с SHIFT или без него.
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('F'), KeyModifiers::SHIFT)),
            Some(Action::FlacSearch)
        );
        assert_eq!(
            km.action_for(&ev(KeyCode::Char('F'), KeyModifiers::NONE)),
            Some(Action::FlacSearch)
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
        // Из настроек: конфликт игнорируется с предупреждением.
        let mut over = BTreeMap::new();
        over.insert("next".to_string(), "q".to_string());
        over.insert("unknown".to_string(), "k".to_string());
        let (km, w) = Keymap::from_settings(&over);
        assert_eq!(w.len(), 2);
        assert_eq!(km.spec(Action::Next).format(), "n");
    }
}
