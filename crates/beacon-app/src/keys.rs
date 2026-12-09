//! Keyboard shortcuts: chords, the built-in bindings, and the user's
//! changes from the `[keys]` section of the config file.

use crate::{panes::Move, shell::Action};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use winit::keyboard::{KeyCode, ModifiersState};

/// A key together with the modifiers held. Keys are physical positions,
/// so bindings do not move when the keyboard layout changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    ctrl: bool,
    shift: bool,
    alt: bool,
    sup: bool,
    key: KeyCode,
}

/// Key names as written in the config file, with how they are displayed.
const KEYS: &[(&str, KeyCode, &str)] = &[
    ("a", KeyCode::KeyA, "A"),
    ("b", KeyCode::KeyB, "B"),
    ("c", KeyCode::KeyC, "C"),
    ("d", KeyCode::KeyD, "D"),
    ("e", KeyCode::KeyE, "E"),
    ("f", KeyCode::KeyF, "F"),
    ("g", KeyCode::KeyG, "G"),
    ("h", KeyCode::KeyH, "H"),
    ("i", KeyCode::KeyI, "I"),
    ("j", KeyCode::KeyJ, "J"),
    ("k", KeyCode::KeyK, "K"),
    ("l", KeyCode::KeyL, "L"),
    ("m", KeyCode::KeyM, "M"),
    ("n", KeyCode::KeyN, "N"),
    ("o", KeyCode::KeyO, "O"),
    ("p", KeyCode::KeyP, "P"),
    ("q", KeyCode::KeyQ, "Q"),
    ("r", KeyCode::KeyR, "R"),
    ("s", KeyCode::KeyS, "S"),
    ("t", KeyCode::KeyT, "T"),
    ("u", KeyCode::KeyU, "U"),
    ("v", KeyCode::KeyV, "V"),
    ("w", KeyCode::KeyW, "W"),
    ("x", KeyCode::KeyX, "X"),
    ("y", KeyCode::KeyY, "Y"),
    ("z", KeyCode::KeyZ, "Z"),
    ("0", KeyCode::Digit0, "0"),
    ("1", KeyCode::Digit1, "1"),
    ("2", KeyCode::Digit2, "2"),
    ("3", KeyCode::Digit3, "3"),
    ("4", KeyCode::Digit4, "4"),
    ("5", KeyCode::Digit5, "5"),
    ("6", KeyCode::Digit6, "6"),
    ("7", KeyCode::Digit7, "7"),
    ("8", KeyCode::Digit8, "8"),
    ("9", KeyCode::Digit9, "9"),
    ("f1", KeyCode::F1, "F1"),
    ("f2", KeyCode::F2, "F2"),
    ("f3", KeyCode::F3, "F3"),
    ("f4", KeyCode::F4, "F4"),
    ("f5", KeyCode::F5, "F5"),
    ("f6", KeyCode::F6, "F6"),
    ("f7", KeyCode::F7, "F7"),
    ("f8", KeyCode::F8, "F8"),
    ("f9", KeyCode::F9, "F9"),
    ("f10", KeyCode::F10, "F10"),
    ("f11", KeyCode::F11, "F11"),
    ("f12", KeyCode::F12, "F12"),
    ("left", KeyCode::ArrowLeft, "Left"),
    ("right", KeyCode::ArrowRight, "Right"),
    ("up", KeyCode::ArrowUp, "Up"),
    ("down", KeyCode::ArrowDown, "Down"),
    ("pageup", KeyCode::PageUp, "PageUp"),
    ("pagedown", KeyCode::PageDown, "PageDown"),
    ("home", KeyCode::Home, "Home"),
    ("end", KeyCode::End, "End"),
    ("insert", KeyCode::Insert, "Insert"),
    ("delete", KeyCode::Delete, "Delete"),
    ("tab", KeyCode::Tab, "Tab"),
    ("enter", KeyCode::Enter, "Enter"),
    ("space", KeyCode::Space, "Space"),
    ("escape", KeyCode::Escape, "Esc"),
    ("backspace", KeyCode::Backspace, "Backspace"),
    ("minus", KeyCode::Minus, "-"),
    ("equal", KeyCode::Equal, "="),
    ("comma", KeyCode::Comma, ","),
    ("period", KeyCode::Period, "."),
    ("slash", KeyCode::Slash, "/"),
    ("backslash", KeyCode::Backslash, "\\"),
    ("semicolon", KeyCode::Semicolon, ";"),
    ("quote", KeyCode::Quote, "'"),
    ("backquote", KeyCode::Backquote, "`"),
    ("bracketleft", KeyCode::BracketLeft, "["),
    ("bracketright", KeyCode::BracketRight, "]"),
];

/// Action names as written in the config file.
const ACTIONS: &[(&str, Action)] = &[
    ("command-palette", Action::TogglePalette),
    ("new-tab", Action::NewTab),
    ("close-tab", Action::CloseCurrentTab),
    ("next-tab", Action::NextTab),
    ("previous-tab", Action::PrevTab),
    ("split-right", Action::SplitRight),
    ("split-down", Action::SplitDown),
    ("close-pane", Action::ClosePane),
    ("zoom-pane", Action::ZoomPane),
    ("increase-font-size", Action::FontBigger),
    ("decrease-font-size", Action::FontSmaller),
    ("reset-font-size", Action::FontReset),
    ("focus-left", Action::FocusPane(Move::Left)),
    ("focus-right", Action::FocusPane(Move::Right)),
    ("focus-up", Action::FocusPane(Move::Up)),
    ("focus-down", Action::FocusPane(Move::Down)),
    ("copy", Action::Copy),
    ("paste", Action::Paste),
    ("scroll-page-up", Action::ScrollPageUp),
    ("scroll-page-down", Action::ScrollPageDown),
    ("toggle-shader", Action::ToggleShader),
    ("toggle-maximize", Action::ToggleMaximize),
    ("minimize", Action::Minimize),
    ("quit", Action::CloseWindow),
];

/// Bindings in effect when the config file says nothing.
const DEFAULTS: &[(&str, &str)] = &[
    ("ctrl+shift+p", "command-palette"),
    ("ctrl+shift+t", "new-tab"),
    ("ctrl+tab", "next-tab"),
    ("ctrl+shift+tab", "previous-tab"),
    ("ctrl+shift+e", "split-right"),
    ("ctrl+shift+o", "split-down"),
    ("ctrl+shift+w", "close-pane"),
    ("ctrl+shift+z", "zoom-pane"),
    ("ctrl+equal", "increase-font-size"),
    ("ctrl+minus", "decrease-font-size"),
    ("ctrl+0", "reset-font-size"),
    ("alt+left", "focus-left"),
    ("alt+right", "focus-right"),
    ("alt+up", "focus-up"),
    ("alt+down", "focus-down"),
    ("ctrl+shift+c", "copy"),
    ("ctrl+shift+v", "paste"),
    ("shift+insert", "paste"),
    ("shift+pageup", "scroll-page-up"),
    ("shift+pagedown", "scroll-page-down"),
    ("f12", "toggle-shader"),
];

impl Chord {
    pub fn new(key: KeyCode, mods: ModifiersState) -> Self {
        Chord { ctrl: mods.control_key(), shift: mods.shift_key(), alt: mods.alt_key(), sup: mods.super_key(), key }
    }

    /// Parse text such as "ctrl+shift+t" or "alt+left".
    pub fn parse(text: &str) -> Option<Self> {
        let mut chord = Chord { ctrl: false, shift: false, alt: false, sup: false, key: KeyCode::Fn };
        let mut key = None;
        for part in text.split('+').map(|p| p.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" | "option" => chord.alt = true,
                "super" | "win" | "cmd" => chord.sup = true,
                name => {
                    if key.is_some() {
                        return None; // two keys in one chord
                    }
                    key = Some(KEYS.iter().find(|(n, ..)| *n == name)?.1);
                }
            }
        }
        chord.key = key?;
        Some(chord)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift"), (self.sup, "Super")] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(KEYS.iter().find(|(_, k, _)| *k == self.key).map_or("?", |(.., label)| label))
    }
}

pub struct Keymap {
    map: HashMap<Chord, Action>,
}

impl Keymap {
    /// The default bindings with the user's `overrides` applied: a chord
    /// mapped to an action name binds it, and to "none" unbinds it.
    /// Entries that cannot be understood are returned as messages.
    pub fn new(overrides: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let action = |name: &str| ACTIONS.iter().find(|(n, _)| *n == name).map(|(_, a)| *a);
        let mut map = HashMap::new();
        for (chord, name) in DEFAULTS {
            map.insert(Chord::parse(chord).expect("default chord"), action(name).expect("default action"));
        }
        let mut problems = Vec::new();
        for (chord_text, name) in overrides {
            let Some(chord) = Chord::parse(chord_text) else {
                problems.push(format!("[keys] \"{chord_text}\" is not a key combination (example: \"ctrl+shift+t\")"));
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            if name == "none" {
                map.remove(&chord);
            } else if let Some(a) = action(&name) {
                map.insert(chord, a);
            } else {
                let known: Vec<&str> = ACTIONS.iter().map(|(n, _)| *n).collect();
                problems.push(format!("[keys] \"{name}\" is not an action; use \"none\" or one of: {}", known.join(", ")));
            }
        }
        (Keymap { map }, problems)
    }

    pub fn get(&self, key: KeyCode, mods: ModifiersState) -> Option<Action> {
        self.map.get(&Chord::new(key, mods)).copied()
    }

    /// One shortcut to show beside each bound action.
    pub fn hints(&self) -> HashMap<Action, String> {
        let mut all: Vec<(String, Action)> = self.map.iter().map(|(c, a)| (c.to_string(), *a)).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0)); // a stable choice when an action has several shortcuts
        let mut hints = HashMap::new();
        for (text, action) in all {
            hints.entry(action).or_insert(text);
        }
        hints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, shift: bool, alt: bool) -> ModifiersState {
        let mut m = ModifiersState::empty();
        m.set(ModifiersState::CONTROL, ctrl);
        m.set(ModifiersState::SHIFT, shift);
        m.set(ModifiersState::ALT, alt);
        m
    }

    #[test]
    fn chords_parse_and_display() {
        let c = Chord::parse("Shift + ctrl+T").unwrap();
        assert_eq!(c, Chord::new(KeyCode::KeyT, mods(true, true, false)));
        assert_eq!(c.to_string(), "Ctrl+Shift+T");
        assert_eq!(Chord::parse("alt+left").unwrap().to_string(), "Alt+Left");
        assert_eq!(Chord::parse("f12").unwrap().to_string(), "F12");
        assert!(Chord::parse("ctrl+shift").is_none(), "no key");
        assert!(Chord::parse("ctrl+a+b").is_none(), "two keys");
        assert!(Chord::parse("ctrl+banana").is_none());
    }

    #[test]
    fn defaults_are_all_valid_and_resolve() {
        let (keys, problems) = Keymap::new(&BTreeMap::new());
        assert!(problems.is_empty());
        assert_eq!(keys.map.len(), DEFAULTS.len());
        assert_eq!(keys.get(KeyCode::KeyT, mods(true, true, false)), Some(Action::NewTab));
        assert_eq!(keys.get(KeyCode::ArrowLeft, mods(false, false, true)), Some(Action::FocusPane(Move::Left)));
        assert_eq!(keys.get(KeyCode::KeyT, mods(true, false, false)), None);
        assert_eq!(keys.hints()[&Action::Paste], "Ctrl+Shift+V");
    }

    #[test]
    fn overrides_rebind_unbind_and_report_mistakes() {
        let overrides: BTreeMap<String, String> = [("alt+left", "none"), ("ctrl+alt+left", "focus-left"), ("ctrl+shift+t", "split-right"), ("ctrl+oops", "new-tab"), ("f5", "fly")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let (keys, problems) = Keymap::new(&overrides);
        assert_eq!(keys.get(KeyCode::ArrowLeft, mods(false, false, true)), None, "unbound, so the shell receives it");
        assert_eq!(keys.get(KeyCode::ArrowLeft, mods(true, false, true)), Some(Action::FocusPane(Move::Left)));
        assert_eq!(keys.get(KeyCode::KeyT, mods(true, true, false)), Some(Action::SplitRight));
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(keys.hints()[&Action::FocusPane(Move::Left)], "Ctrl+Alt+Left");
        assert!(!keys.hints().contains_key(&Action::NewTab));
    }
}
