//! The settings dialog: every option of the config file as a control.
//!
//! The dialog owns no settings. It shows what the current [`Config`]
//! says and answers input with [`Edit`]s, changes to the config file,
//! which the application applies to the file and then to itself. So the
//! file stays the single source of truth, and whatever the user wrote
//! there by hand (comments, ordering) is kept.

use crate::{
    config::{Config, Hex},
    keys::{self, Binding, Chord},
    shell::EditKey,
    theme::{Backdrop, Theme},
};
use beacon_render::{Font, Fonts};
use beacon_ui::{self as ui, Color, El, Frame, Id, TextInput};
use winit::keyboard::{KeyCode, ModifiersState};

/// Element ids of the dialog start here; the rest is an index into the
/// controls of the frame being shown.
pub const ID_BASE: Id = 5_000_000;

/// One change to the config file: set the value at a path of table
/// keys, or remove it (which brings back the default).
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: Vec<String>,
    pub value: Option<Val>,
}

/// A value the dialog writes to the config file.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(String),
    Number(f64),
    Flag(bool),
}

impl From<&str> for Val {
    fn from(v: &str) -> Self {
        Val::Text(v.to_string())
    }
}

impl From<String> for Val {
    fn from(v: String) -> Self {
        Val::Text(v)
    }
}

impl From<f64> for Val {
    fn from(v: f64) -> Self {
        Val::Number(v)
    }
}

impl From<bool> for Val {
    fn from(v: bool) -> Self {
        Val::Flag(v)
    }
}

impl Val {
    fn toml(&self) -> toml_edit::Value {
        match self {
            Val::Text(v) => v.as_str().into(),
            Val::Number(v) => (*v).into(),
            Val::Flag(v) => (*v).into(),
        }
    }
}

fn set(path: &[&str], value: impl Into<Val>) -> Edit {
    Edit { path: path.iter().map(|s| s.to_string()).collect(), value: Some(value.into()) }
}

fn unset(path: &[&str]) -> Edit {
    Edit { path: path.iter().map(|s| s.to_string()).collect(), value: None }
}

/// `text`, a config file, with `edits` made to it. Everything else in
/// the file stays as it was, comments included.
pub fn apply(text: &str, edits: &[Edit]) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("the file has a mistake, fix it first: {e}"))?;
    for edit in edits {
        let Some((key, tables)) = edit.path.split_last() else { continue };
        let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
        let mut missing = false;
        for name in tables {
            if !table.contains_key(name) {
                if edit.value.is_none() {
                    missing = true; // nothing to remove
                    break;
                }
                table.insert(name, toml_edit::table());
            }
            table = table.get_mut(name).and_then(|item| item.as_table_like_mut()).ok_or_else(|| format!("\"{name}\" is not a table"))?;
        }
        if missing {
            continue;
        }
        match &edit.value {
            Some(value) => match table.get_mut(key) {
                // Keep the comment that follows the old value on its line.
                Some(toml_edit::Item::Value(old)) => {
                    let decor = old.decor().clone();
                    *old = value.toml();
                    *old.decor_mut() = decor;
                }
                _ => {
                    table.insert(key, toml_edit::Item::Value(value.toml()));
                }
            },
            None => {
                table.remove(key);
            }
        }
    }
    Ok(doc.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Appearance,
    Colors,
    Text,
    Terminal,
    Keys,
}

/// Pages in sidebar order, with their names and icons (Segoe Fluent Icons).
const PAGES: [(Page, &str, &str); 5] = [
    (Page::Appearance, "Appearance", "\u{E771}"),
    (Page::Colors, "Colours", "\u{E790}"),
    (Page::Text, "Text", "\u{E8D2}"),
    (Page::Terminal, "Terminal", "\u{E756}"),
    (Page::Keys, "Shortcuts", "\u{E765}"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slider {
    Opacity,
    TabOpacity,
    Padding,
    FontSize,
}

impl Slider {
    /// Smallest value, largest value, and the step values snap to.
    fn range(self) -> (f32, f32, f32) {
        match self {
            Slider::Opacity => (0.2, 1.0, 0.01),
            Slider::TabOpacity => (0.0, 1.0, 0.01),
            Slider::Padding => (0.0, 40.0, 1.0),
            Slider::FontSize => (8.0, 36.0, 0.5),
        }
    }

    fn path(self) -> [&'static str; 2] {
        match self {
            Slider::Opacity => ["window", "opacity"],
            Slider::TabOpacity => ["window", "tab-opacity"],
            Slider::Padding => ["window", "padding"],
            Slider::FontSize => ["font", "size"],
        }
    }

    fn get(self, c: &Config) -> f32 {
        match self {
            Slider::Opacity => c.window.opacity,
            Slider::TabOpacity => c.window.tab_opacity,
            Slider::Padding => c.window.padding,
            Slider::FontSize => c.font.size,
        }
    }

    fn show(self, v: f32) -> String {
        match self {
            Slider::Opacity | Slider::TabOpacity => format!("{:.0}%", v * 100.0),
            Slider::Padding => format!("{v:.0} px"),
            Slider::FontSize => format!("{v:.1}"),
        }
    }

    fn edit(self, v: f32) -> Edit {
        let (min, max, step) = self.range();
        let snapped = ((v.clamp(min, max) / step).round() * step).clamp(min, max);
        // Through hundredths, so the file says 0.85 and not 0.8500000238.
        set(&self.path(), (snapped * 100.0).round() as f64 / 100.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Toggle {
    Shader,
    Persist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Shell,
    ShaderFile,
    AgentCommand,
    AgentRepo,
    Color(usize),
    FontFilter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FontSlot {
    Terminal,
    Interface,
}

impl FontSlot {
    fn path(self) -> [&'static str; 2] {
        match self {
            FontSlot::Terminal => ["font", "family"],
            FontSlot::Interface => ["font", "ui-family"],
        }
    }
}

/// The colours of the theme: config key, name, and what it colours.
const COLORS: [(&str, &str, &str); 10] = [
    ("background", "Terminal background", "Behind the text in every pane"),
    ("foreground", "Terminal text", "Text that sets no colour of its own"),
    ("selection", "Selection", "Behind selected terminal text"),
    ("accent", "Accent", "Cursor in fields, highlights, active marks"),
    ("chrome", "Window", "Title bar and the area around panes"),
    ("tab", "Active tab", "The tab that is showing"),
    ("text", "Interface text", "Tab titles, menus, this dialog"),
    ("text-dim", "Secondary text", "Hints, descriptions, inactive tabs"),
    ("panel", "Panels", "The command palette, notices, this dialog"),
    ("danger", "Danger", "The close button and errors"),
];

fn pack(c: Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (b(c[0]) << 16) | (b(c[1]) << 8) | b(c[2])
}

/// The colour in effect for entry `i` of [`COLORS`].
fn color_now(i: usize, t: &Theme) -> u32 {
    match i {
        0 => t.term_bg,
        1 => t.term_fg,
        2 => t.selection,
        3 => pack(t.accent),
        4 => pack(t.chrome),
        5 => pack(t.tab_active),
        6 => pack(t.text),
        7 => pack(t.text_dim),
        8 => pack(t.panel),
        _ => pack(t.danger),
    }
}

/// Whether the config file sets entry `i` of [`COLORS`].
fn color_set(i: usize, c: &Config) -> bool {
    let t = &c.theme;
    let all: [Option<Hex>; 10] = [t.background, t.foreground, t.selection, t.accent, t.chrome, t.tab, t.text, t.text_dim, t.panel, t.danger];
    all[i].is_some()
}

/// Colour picker grid: hues across, and for the shades saturation across
/// and brightness down.
const HUES: u8 = 24;
const SHADE_COLS: u8 = 24;
const SHADE_ROWS: u8 = 7;

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h6 = (h.rem_euclid(360.0)) / 60.0;
    let (c, x) = (v * s, v * s * (1.0 - (h6 % 2.0 - 1.0).abs()));
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    pack([r + m, g + m, b + m, 1.0])
}

fn rgb_to_hsv(rgb: u32) -> [f32; 3] {
    let (r, g, b) = (((rgb >> 16) & 255) as f32 / 255.0, ((rgb >> 8) & 255) as f32 / 255.0, (rgb & 255) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, if max == 0.0 { 0.0 } else { d / max }, max]
}

fn shade_at(col: u8, row: u8) -> (f32, f32) {
    (col as f32 / (SHADE_COLS - 1) as f32, 1.0 - row as f32 / (SHADE_ROWS - 1) as f32 * 0.88)
}

fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.trim().trim_start_matches('#');
    (digits.len() == 6).then(|| u32::from_str_radix(digits, 16).ok()).flatten()
}

/// "focus-left" becomes "Focus left".
fn action_label(name: &str) -> String {
    let mut label = name.replace('-', " ");
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    label
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ctl {
    Scrim,
    Panel,
    Close,
    Page(Page),
    Toggle(Toggle),
    Slider(Slider),
    Step(Slider, i8),
    Backdrop(Backdrop),
    Field(Field),
    Swatch(usize),
    ColorReset(usize),
    Hue(u8),
    Shade(u8, u8),
    FontOpen(FontSlot),
    FontPick(usize),
    FontReset(FontSlot),
    /// Record a new shortcut for action number n.
    KeyAdd(usize),
    /// Remove binding number n of the list being shown.
    KeyRemove(usize),
    KeysReset,
}

/// What the dialog needs to know about the application to draw itself.
pub struct Cx<'a> {
    /// Display scale factor.
    pub s: f32,
    pub theme: &'a Theme,
    pub config: &'a Config,
    /// Window size in pixels.
    pub window: (f32, f32),
    pub bindings: &'a [Binding],
    /// Installed font families: fixed-width ones, and all of them.
    pub mono_fonts: &'a [String],
    pub all_fonts: &'a [String],
    /// The font families in use.
    pub fonts: &'a Fonts,
    /// Where the settings are saved.
    pub file: &'a str,
}

pub struct Settings {
    page: Page,
    /// Index of the first row shown, when a page is taller than the dialog.
    scroll: usize,
    /// The controls of the frame last built; element ids index into it.
    hits: Vec<Ctl>,
    /// The text field being edited.
    focus: Option<(Field, TextInput)>,
    /// The control the pressed mouse button is working.
    drag: Option<Ctl>,
    /// The colour whose picker is open, and the picker's position.
    color_open: Option<usize>,
    hsv: [f32; 3],
    /// The font list that is open, its first row and its marked row.
    font_open: Option<FontSlot>,
    font_first: usize,
    font_marked: usize,
    /// The action a shortcut is being recorded for.
    recording: Option<usize>,
    /// The row holding the open picker or list, and whether it was just
    /// opened and should be scrolled into view.
    popup_row: Option<usize>,
    reveal: bool,
    /// Set when the user asked to close the dialog.
    pub closed: bool,
}

const FONT_ROWS: usize = 7;

impl Settings {
    pub fn new() -> Self {
        Settings { page: Page::Appearance, scroll: 0, hits: Vec::new(), focus: None, drag: None, color_open: None, hsv: [0.0; 3], font_open: None, font_first: 0, font_marked: 0, recording: None, popup_row: None, reveal: false, closed: false }
    }

    /// The dialog on a named page, optionally with that page's pop-up
    /// part open ("colours+", "text+", "shortcuts+"), for screenshots.
    pub fn at(page: &str, cx: &Cx<'_>) -> Self {
        let mut st = Self::new();
        let (name, open) = match page.strip_suffix('+') {
            Some(name) => (name, true),
            None => (page, false),
        };
        st.page = PAGES.iter().find(|(_, label, _)| label.eq_ignore_ascii_case(name)).map_or(Page::Appearance, |(p, ..)| *p);
        st.reveal = open;
        if open {
            match st.page {
                Page::Colors => {
                    st.color_open = Some(3);
                    st.hsv = rgb_to_hsv(color_now(3, cx.theme));
                }
                Page::Text => {
                    st.font_open = Some(FontSlot::Terminal);
                    st.focus = Some((Field::FontFilter, TextInput::default()));
                }
                Page::Keys => st.recording = Some(1),
                _ => {}
            }
        }
        st
    }

    fn id(&mut self, ctl: Ctl) -> Id {
        self.hits.push(ctl);
        ID_BASE + (self.hits.len() - 1) as Id
    }

    fn ctl(&self, id: Id) -> Option<Ctl> {
        self.hits.get(id.checked_sub(ID_BASE)? as usize).copied()
    }

    fn id_of(&self, ctl: Ctl) -> Option<Id> {
        self.hits.iter().position(|c| *c == ctl).map(|i| ID_BASE + i as Id)
    }

    /// The font families matching what is typed in the open font list.
    fn font_matches<'a>(&self, cx: &'a Cx<'_>) -> Vec<&'a String> {
        let all = match self.font_open {
            Some(FontSlot::Terminal) => cx.mono_fonts,
            _ => cx.all_fonts,
        };
        let query = match &self.focus {
            Some((Field::FontFilter, input)) => input.text().to_lowercase(),
            _ => String::new(),
        };
        all.iter().filter(|name| name.to_lowercase().contains(&query)).collect()
    }

    // ------------------------------------------------------------ input

    fn field_value(field: Field, cx: &Cx<'_>) -> String {
        match field {
            Field::Shell => cx.config.shell.clone(),
            Field::ShaderFile => cx.config.window.shader_file.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            Field::AgentCommand => cx.config.agent.command.clone(),
            Field::AgentRepo => cx.config.agent.repo.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            Field::Color(i) => format!("#{:06x}", color_now(i, cx.theme)),
            Field::FontFilter => String::new(),
        }
    }

    /// Leave the text field being edited, saving what was typed.
    fn commit(&mut self) -> Vec<Edit> {
        let Some((field, input)) = self.focus.take() else { return Vec::new() };
        let text = input.text().trim();
        match field {
            Field::Shell if text.is_empty() => vec![unset(&["shell"])],
            Field::Shell => vec![set(&["shell"], text)],
            Field::ShaderFile if text.is_empty() => vec![unset(&["window", "shader-file"])],
            Field::ShaderFile => vec![set(&["window", "shader-file"], text)],
            Field::AgentCommand if text.is_empty() => vec![unset(&["agent", "command"])],
            Field::AgentCommand => vec![set(&["agent", "command"], text)],
            Field::AgentRepo if text.is_empty() => vec![unset(&["agent", "repo"])],
            Field::AgentRepo => vec![set(&["agent", "repo"], text)],
            Field::Color(i) => match parse_hex(text) {
                Some(rgb) => {
                    self.hsv = rgb_to_hsv(rgb);
                    vec![set(&["theme", COLORS[i].0], format!("#{rgb:06x}"))]
                }
                None => Vec::new(), // not a colour: keep the old one
            },
            Field::FontFilter => Vec::new(),
        }
    }

    fn pick_color(&mut self, ctl: Ctl) -> Vec<Edit> {
        let Some(i) = self.color_open else { return Vec::new() };
        match ctl {
            Ctl::Hue(n) => {
                self.hsv[0] = n as f32 * 360.0 / HUES as f32;
                if self.hsv[1] < 0.15 {
                    self.hsv[1] = 0.6; // a hue shows nothing on a grey
                }
                if self.hsv[2] < 0.15 {
                    self.hsv[2] = 0.8;
                }
            }
            Ctl::Shade(col, row) => (self.hsv[1], self.hsv[2]) = shade_at(col, row),
            _ => return Vec::new(),
        }
        vec![set(&["theme", COLORS[i].0], format!("#{:06x}", hsv_to_rgb(self.hsv[0], self.hsv[1], self.hsv[2])))]
    }

    fn slide(&self, slider: Slider, frame: &Frame, pointer: (f32, f32), s: f32) -> Vec<Edit> {
        let Some(rect) = self.id_of(Ctl::Slider(slider)).and_then(|id| frame.rect(id)) else { return Vec::new() };
        let knob = 14.0 * s;
        let t = ((pointer.0 - rect.x - knob / 2.0) / (rect.w - knob).max(1.0)).clamp(0.0, 1.0);
        let (min, max, _) = slider.range();
        vec![slider.edit(min + (max - min) * t)]
    }

    /// The left mouse button went down at `pointer`.
    pub fn press(&mut self, frame: &Frame, pointer: (f32, f32), cx: &Cx<'_>) -> Vec<Edit> {
        let ctl = frame.hit(pointer.0, pointer.1).and_then(|id| self.ctl(id));
        let mut edits = Vec::new();
        // Clicking away from a text field finishes it.
        if self.focus.as_ref().is_some_and(|(f, _)| ctl != Some(Ctl::Field(*f)) && !(*f == Field::FontFilter && matches!(ctl, Some(Ctl::FontPick(_))))) {
            edits.extend(self.commit());
        }
        if !matches!(ctl, Some(Ctl::KeyAdd(_))) {
            self.recording = None;
        }
        let Some(ctl) = ctl else { return edits };
        match ctl {
            Ctl::Scrim | Ctl::Close => self.closed = true,
            Ctl::Panel => {}
            Ctl::Page(page) => {
                *self = Settings { page, hits: std::mem::take(&mut self.hits), ..Settings::new() };
            }
            Ctl::Toggle(Toggle::Shader) => edits.push(set(&["window", "shader"], !cx.config.window.shader)),
            Ctl::Toggle(Toggle::Persist) => edits.push(set(&["session", "persist"], !cx.config.session.persist)),
            Ctl::Slider(slider) => {
                self.drag = Some(ctl);
                edits.extend(self.slide(slider, frame, pointer, cx.s));
            }
            Ctl::Step(slider, direction) => {
                let step = if slider == Slider::FontSize { 1.0 } else { slider.range().2 };
                edits.push(slider.edit(slider.get(cx.config) + step * direction as f32));
            }
            Ctl::Backdrop(backdrop) => edits.push(set(&["window", "backdrop"], format!("{backdrop:?}").to_lowercase())),
            Ctl::Field(field) => {
                if !self.focus.as_ref().is_some_and(|(f, _)| *f == field) {
                    let mut input = TextInput::default();
                    input.insert(&Self::field_value(field, cx));
                    self.focus = Some((field, input));
                }
            }
            Ctl::Swatch(i) => {
                self.color_open = if self.color_open == Some(i) { None } else { Some(i) };
                self.reveal = true;
                self.hsv = rgb_to_hsv(color_now(i, cx.theme));
            }
            Ctl::ColorReset(i) => edits.push(unset(&["theme", COLORS[i].0])),
            Ctl::Hue(_) | Ctl::Shade(..) => {
                self.drag = Some(ctl);
                edits.extend(self.pick_color(ctl));
            }
            Ctl::FontOpen(slot) => {
                let opening = self.font_open != Some(slot);
                self.font_open = opening.then_some(slot);
                self.reveal = true;
                self.focus = opening.then(|| (Field::FontFilter, TextInput::default()));
                (self.font_first, self.font_marked) = (0, 0);
            }
            Ctl::FontPick(n) => {
                if let (Some(slot), Some(name)) = (self.font_open, self.font_matches(cx).get(n)) {
                    edits.push(set(&slot.path(), name.as_str()));
                }
                (self.font_open, self.focus) = (None, None);
            }
            Ctl::FontReset(slot) => edits.push(unset(&slot.path())),
            Ctl::KeyAdd(n) => self.recording = if self.recording == Some(n) { None } else { Some(n) },
            Ctl::KeyRemove(n) => {
                if let Some(b) = cx.bindings.get(n) {
                    // A built-in shortcut is switched off; one the user added is taken out.
                    edits.push(if keys::is_default(&b.chord) { set(&["keys", &b.chord], "none") } else { unset(&["keys", &b.chord]) });
                }
            }
            Ctl::KeysReset => edits.push(unset(&["keys"])),
        }
        edits
    }

    /// The pointer moved with the button held.
    pub fn drag(&mut self, frame: &Frame, pointer: (f32, f32), cx: &Cx<'_>) -> Vec<Edit> {
        match self.drag {
            Some(Ctl::Slider(slider)) => self.slide(slider, frame, pointer, cx.s),
            Some(Ctl::Hue(_)) => match frame.hit(pointer.0, pointer.1).and_then(|id| self.ctl(id)) {
                Some(over @ Ctl::Hue(_)) => self.pick_color(over),
                _ => Vec::new(),
            },
            Some(Ctl::Shade(..)) => match frame.hit(pointer.0, pointer.1).and_then(|id| self.ctl(id)) {
                Some(over @ Ctl::Shade(..)) => self.pick_color(over),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Whether the next key press is taken as a new shortcut.
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    /// Whether a mouse drag is working a control.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The wheel turned; positive `rows` is up.
    pub fn wheel(&mut self, rows: f32, cx: &Cx<'_>) {
        let step = |at: usize, max: usize| (at as f32 - rows.signum() * rows.abs().ceil().max(1.0)).clamp(0.0, max as f32) as usize;
        if self.font_open.is_some() {
            let max = self.font_matches(cx).len().saturating_sub(FONT_ROWS);
            self.font_first = step(self.font_first, max);
        } else {
            self.scroll = step(self.scroll, 64);
        }
    }

    /// A key went down. `code` and `mods` are the physical key, for
    /// recording shortcuts; `edit` and `text` are what it means in a
    /// text field.
    pub fn key(&mut self, code: Option<KeyCode>, mods: ModifiersState, edit: Option<EditKey>, text: Option<&str>, cx: &Cx<'_>) -> Vec<Edit> {
        if let Some(n) = self.recording {
            if edit == Some(EditKey::Escape) && mods.is_empty() {
                self.recording = None;
            } else if let Some(chord) = code.map(|code| Chord::new(code, mods)).filter(Chord::bindable).and_then(|c| c.config_text())
                && let Some((name, _)) = keys::actions().nth(n)
            {
                self.recording = None;
                // Back to a built-in shortcut needs no entry of its own.
                return vec![if keys::default_action(&chord) == Some(name) { unset(&["keys", &chord]) } else { set(&["keys", &chord], name) }];
            }
            return Vec::new(); // a modifier on its own, or a key that cannot be bound
        }
        let font_list = self.font_open.is_some();
        let matches = if font_list { self.font_matches(cx).len() } else { 0 };
        let Some((field, input)) = &mut self.focus else {
            if edit == Some(EditKey::Escape) {
                self.closed = true;
            }
            return Vec::new();
        };
        match edit {
            Some(EditKey::Escape) => {
                (self.focus, self.font_open) = (None, None); // what was typed is dropped
            }
            Some(EditKey::Enter) if *field == Field::FontFilter => {
                let n = self.font_marked;
                return self.press_font(n, cx);
            }
            Some(EditKey::Enter) => return self.commit(),
            Some(EditKey::Up) if font_list => self.font_marked = self.font_marked.saturating_sub(1),
            Some(EditKey::Down) if font_list => self.font_marked = (self.font_marked + 1).min(matches.saturating_sub(1)),
            Some(EditKey::Backspace) => input.backspace(),
            Some(EditKey::Delete) => input.delete(),
            Some(EditKey::Left) => input.left(),
            Some(EditKey::Right) => input.right(),
            Some(EditKey::Home) => input.home(),
            Some(EditKey::End) => input.end(),
            Some(EditKey::Up | EditKey::Down) => {}
            None => {
                if let Some(text) = text.filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control())) {
                    input.insert(text);
                    if font_list {
                        (self.font_first, self.font_marked) = (0, 0);
                    }
                }
            }
        }
        // Keep the marked font in view.
        if font_list {
            self.font_first = self.font_first.min(self.font_marked).max((self.font_marked + 1).saturating_sub(FONT_ROWS));
        }
        Vec::new()
    }

    fn press_font(&mut self, n: usize, cx: &Cx<'_>) -> Vec<Edit> {
        let edit = match (self.font_open, self.font_matches(cx).get(n)) {
            (Some(slot), Some(name)) => vec![set(&slot.path(), name.as_str())],
            _ => Vec::new(),
        };
        (self.font_open, self.focus) = (None, None);
        edit
    }

    // ------------------------------------------------------------ drawing

    fn field(&mut self, field: Field, width: f32, placeholder: &str, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        let id = self.id(Ctl::Field(field));
        let mono = !matches!(field, Field::FontFilter);
        let font = if mono { Font::Mono } else { Font::Ui };
        let px = if mono { 12.0 * s } else { 12.5 * s };
        let mut el = ui::row().id(id).w(width).h(30.0 * s).pad(10.0 * s, 0.0).radius(6.0 * s).bg(ui::rgba(0x000000, 0.28));
        match &self.focus {
            Some((f, input)) if *f == field => {
                el = el.border(1.0, t.accent);
                if !input.before_caret().is_empty() {
                    el = el.child(ui::text(input.before_caret(), px, t.text).font(font));
                }
                el = el.child(El::default().w((1.5 * s).round().max(1.0)).h(16.0 * s).bg(t.accent));
                if input.text().is_empty() {
                    el = el.child(El::default().w(3.0 * s)).child(ui::text(placeholder, px, t.text_dim).font(font).truncate());
                } else if !input.after_caret().is_empty() {
                    el = el.child(ui::text(input.after_caret(), px, t.text).font(font).truncate());
                }
            }
            _ => {
                let value = Self::field_value(field, cx);
                el = el.border(1.0, t.panel_border).hover_bg(ui::rgba(0x000000, 0.4));
                el = el.child(if value.is_empty() { ui::text(placeholder, px, t.text_dim).font(font).truncate() } else { ui::text(value, px, t.text).font(font).truncate() });
            }
        }
        el
    }

    fn toggle(&mut self, toggle: Toggle, on: bool, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        let knob = El::default().w(14.0 * s).h(14.0 * s).radius(7.0 * s).bg(if on { ui::rgb(0xffffff) } else { t.text_dim });
        let mut el = ui::row().id(self.id(Ctl::Toggle(toggle))).w(38.0 * s).h(20.0 * s).pad(3.0 * s, 0.0).radius(10.0 * s);
        el = if on { el.bg(t.accent).child(ui::spacer()).child(knob) } else { el.bg(t.hover_strong).border(1.0, t.panel_border).child(knob) };
        el
    }

    fn slider(&mut self, slider: Slider, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        let (min, max, _) = slider.range();
        let value = slider.get(cx.config).clamp(min, max);
        let (width, knob) = (190.0 * s, 14.0 * s);
        let filled = ((value - min) / (max - min) * (width - knob)).round();
        let track = ui::row()
            .id(self.id(Ctl::Slider(slider)))
            .w(width)
            .h(24.0 * s)
            .child(El::default().w(filled).h(4.0 * s).radius(2.0 * s).bg(t.accent))
            .child(El::default().w(knob).h(knob).radius(knob / 2.0).bg(ui::rgb(0xffffff)))
            .child(El::default().grow().h(4.0 * s).radius(2.0 * s).bg(t.hover_strong));
        ui::row().gap(12.0 * s).child(track).child(ui::row().w(52.0 * s).child(ui::spacer()).child(ui::text(slider.show(value), 12.0 * s, t.text_dim)))
    }

    fn button(&mut self, ctl: Ctl, label: &str, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        ui::row().id(self.id(ctl)).h(28.0 * s).pad(12.0 * s, 0.0).radius(6.0 * s).bg(t.hover).hover_bg(t.hover_strong).border(1.0, t.panel_border).child(ui::text(label, 12.0 * s, t.text))
    }

    fn icon_button(&mut self, ctl: Ctl, glyph: &str, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        ui::row().id(self.id(ctl)).w(26.0 * s).h(26.0 * s).center().radius(6.0 * s).hover_bg(t.hover_strong).hover_fg(t.text).child(ui::text(glyph, 11.0 * s, t.text_dim).font(Font::Icons))
    }

    /// A row of a page: what the setting is on the left, its control on the right.
    fn setting(title: &str, about: &str, control: El, cx: &Cx<'_>) -> (f32, El) {
        let (s, t) = (cx.s, cx.theme);
        let words = ui::col().grow().gap(3.0 * s).child(ui::text(title, 13.0 * s, t.text).truncate()).child(ui::text(about, 11.5 * s, t.text_dim).truncate());
        (56.0 * s, ui::row().h(56.0 * s).gap(16.0 * s).child(words).child(control))
    }

    fn heading(title: &str, cx: &Cx<'_>) -> (f32, El) {
        (34.0 * cx.s, ui::row().h(34.0 * cx.s).child(ui::text(title.to_uppercase(), 10.5 * cx.s, cx.theme.text_dim).bold()))
    }

    fn appearance(&mut self, cx: &Cx<'_>) -> Vec<(f32, El)> {
        let (s, t, c) = (cx.s, cx.theme, cx.config);
        let mut backdrops = ui::row().pad(2.0 * s, 0.0).h(30.0 * s).gap(2.0 * s).radius(7.0 * s).bg(ui::rgba(0x000000, 0.28)).border(1.0, t.panel_border);
        for (backdrop, label) in [(Backdrop::None, "None"), (Backdrop::Mica, "Mica"), (Backdrop::Acrylic, "Acrylic"), (Backdrop::Tabbed, "Tabbed")] {
            let on = c.window.backdrop == backdrop;
            let mut option = ui::row().id(self.id(Ctl::Backdrop(backdrop))).h(24.0 * s).pad(11.0 * s, 0.0).radius(5.0 * s).child(ui::text(label, 12.0 * s, if on { t.text } else { t.text_dim }));
            option = if on { option.bg(t.selected).border(1.0, t.accent) } else { option.hover_bg(t.hover) };
            backdrops = backdrops.child(option);
        }
        let opacity = self.slider(Slider::Opacity, cx);
        let tab_opacity = self.slider(Slider::TabOpacity, cx);
        let padding = self.slider(Slider::Padding, cx);
        let shader = self.toggle(Toggle::Shader, c.window.shader, cx);
        let shader_file = self.field(Field::ShaderFile, 300.0 * s, "built-in effect", cx);
        vec![
            Self::heading("Window", cx),
            Self::setting("Opacity", "How solid the window and terminal background are", opacity, cx),
            Self::setting("Active tab opacity", "How solid the highlight of the active tab is", tab_opacity, cx),
            Self::setting("Backdrop", "What Windows draws behind a see-through window. Applies after a restart", backdrops, cx),
            Self::setting("Padding", "Space between a pane's edge and its text", padding, cx),
            Self::heading("Effects", cx),
            Self::setting("Shader effect", "Post-process the terminal with a shader (F12 switches it too)", shader, cx),
            Self::setting("Shader file", "A Ghostty or Shadertoy style GLSL file; empty for the built-in effect", shader_file, cx),
        ]
    }

    fn colors(&mut self, cx: &Cx<'_>) -> Vec<(f32, El)> {
        let (s, t) = (cx.s, cx.theme);
        let mut rows = Vec::new();
        for (i, (_, name, about)) in COLORS.iter().enumerate() {
            let now = color_now(i, t);
            let hex = self.field(Field::Color(i), 92.0 * s, "#rrggbb", cx);
            let open = self.color_open == Some(i);
            let swatch = El::default().id(self.id(Ctl::Swatch(i))).w(40.0 * s).h(24.0 * s).radius(6.0 * s).bg(ui::rgb(now)).border(if open { 2.0 } else { 1.0 }, if open { t.accent } else { t.panel_border });
            let reset = if color_set(i, cx.config) { self.icon_button(Ctl::ColorReset(i), "\u{E7A7}", cx) } else { El::default().w(26.0 * s) };
            let words = ui::col().grow().gap(3.0 * s).child(ui::text(*name, 13.0 * s, t.text).truncate()).child(ui::text(*about, 11.5 * s, t.text_dim).truncate());
            rows.push((46.0 * s, ui::row().h(46.0 * s).gap(10.0 * s).child(words).child(reset).child(hex).child(swatch)));
            if open {
                self.popup_row = Some(rows.len());
                rows.push(self.picker(now, cx));
            }
        }
        rows
    }

    /// The colour picker: a strip of hues over a grid of shades.
    fn picker(&mut self, now: u32, cx: &Cx<'_>) -> (f32, El) {
        let (s, t) = (cx.s, cx.theme);
        let cell = (15.0 * s).round();
        let [h, sat, val] = self.hsv;
        let hue_now = ((h / 360.0 * HUES as f32).round() as u8) % HUES;
        let mut hues = ui::row();
        for n in 0..HUES {
            let mut c = El::default().id(self.id(Ctl::Hue(n))).w(cell).h(cell).bg(ui::rgb(hsv_to_rgb(n as f32 * 360.0 / HUES as f32, 0.85, 1.0)));
            if n == hue_now && sat > 0.05 {
                c = c.border(2.0, ui::rgb(0xffffff));
            }
            hues = hues.child(c);
        }
        let mut shades = ui::col();
        for row in 0..SHADE_ROWS {
            let mut line = ui::row();
            for col in 0..SHADE_COLS {
                let (cs, cv) = shade_at(col, row);
                let rgb = hsv_to_rgb(h, cs, cv);
                let mut c = El::default().id(self.id(Ctl::Shade(col, row))).w(cell).h(cell).bg(ui::rgb(rgb));
                if (cs - sat).abs() < 0.5 / SHADE_COLS as f32 && (cv - val).abs() < 0.07 || rgb == now {
                    c = c.border(2.0, if cv > 0.6 && cs < 0.5 { ui::rgb(0x000000) } else { ui::rgb(0xffffff) });
                }
                line = line.child(c);
            }
            shades = shades.child(line);
        }
        let height = cell * (SHADE_ROWS as f32 + 1.0) + 30.0 * s;
        let grid = ui::col().gap(6.0 * s).child(hues).child(shades);
        (height, ui::row().h(height).child(ui::spacer()).child(ui::col().pad(10.0 * s, 9.0 * s).radius(8.0 * s).bg(ui::rgba(0x000000, 0.28)).border(1.0, t.panel_border).child(grid)))
    }

    fn font_choice(&mut self, slot: FontSlot, title: &str, about: &str, rows: &mut Vec<(f32, El)>, cx: &Cx<'_>) {
        let (s, t) = (cx.s, cx.theme);
        let (name, overridden) = match slot {
            FontSlot::Terminal => (&cx.fonts.mono, cx.config.font.family.is_some()),
            FontSlot::Interface => (&cx.fonts.ui, cx.config.font.ui_family.is_some()),
        };
        let open = self.font_open == Some(slot);
        let reset = if overridden { self.icon_button(Ctl::FontReset(slot), "\u{E7A7}", cx) } else { El::default().w(26.0 * s) };
        let mut choice = ui::row().id(self.id(Ctl::FontOpen(slot))).w(260.0 * s).h(30.0 * s).pad(10.0 * s, 0.0).gap(8.0 * s).radius(6.0 * s).bg(ui::rgba(0x000000, 0.28)).hover_bg(ui::rgba(0x000000, 0.4));
        choice = choice.border(1.0, if open { t.accent } else { t.panel_border }).child(ui::text(name.as_str(), 12.5 * s, t.text).truncate()).child(ui::spacer()).child(ui::text(if open { "\u{E70E}" } else { "\u{E70D}" }, 9.0 * s, t.text_dim).font(Font::Icons));
        rows.push(Self::setting(title, about, ui::row().gap(6.0 * s).child(reset).child(choice), cx));
        if !open {
            return;
        }
        // The list: a filter field, then the matching families.
        let matches: Vec<String> = self.font_matches(cx).into_iter().cloned().collect();
        let filter = self.field(Field::FontFilter, 260.0 * s, "Type to filter", cx);
        let mut list = ui::col().w(260.0 * s).gap(1.0 * s).child(filter).child(El::default().h(4.0 * s));
        for (n, family) in matches.iter().enumerate().skip(self.font_first).take(FONT_ROWS) {
            let mut item = ui::row().id(self.id(Ctl::FontPick(n))).h(26.0 * s).pad(10.0 * s, 0.0).radius(5.0 * s).hover_bg(t.hover).child(ui::text(family.as_str(), 12.5 * s, t.text).truncate());
            if n == self.font_marked {
                item = item.bg(t.selected);
            }
            if family == name {
                item = item.child(ui::spacer()).child(ui::text("\u{E73E}", 10.0 * s, t.accent).font(Font::Icons));
            }
            list = list.child(item);
        }
        if matches.is_empty() {
            list = list.child(ui::row().h(26.0 * s).pad(10.0 * s, 0.0).child(ui::text("No font with that name", 12.0 * s, t.text_dim)));
        } else if matches.len() > FONT_ROWS {
            list = list.child(ui::row().h(20.0 * s).pad(10.0 * s, 0.0).child(ui::text(format!("{} of {} \u{2014} scroll for more", (self.font_first + FONT_ROWS).min(matches.len()), matches.len()), 11.0 * s, t.text_dim)));
        }
        let height = 30.0 * s + 4.0 * s + (FONT_ROWS as f32) * 27.0 * s + 20.0 * s + 16.0 * s;
        self.popup_row = Some(rows.len());
        rows.push((height, ui::row().h(height).child(ui::spacer()).child(ui::col().h(height - 6.0 * s).pad(8.0 * s, 8.0 * s).radius(8.0 * s).bg(t.panel).border(1.0, t.panel_border).child(list))));
    }

    fn text(&mut self, cx: &Cx<'_>) -> Vec<(f32, El)> {
        let (s, t) = (cx.s, cx.theme);
        let mut rows = vec![Self::heading("Terminal", cx)];
        self.font_choice(FontSlot::Terminal, "Font", "Fixed-width fonts installed on this computer", &mut rows, cx);
        let size = ui::row().gap(6.0 * s).child(self.icon_button(Ctl::Step(Slider::FontSize, -1), "\u{E738}", cx)).child(self.slider(Slider::FontSize, cx)).child(self.icon_button(Ctl::Step(Slider::FontSize, 1), "\u{E710}", cx));
        rows.push(Self::setting("Size", "Ctrl+= and Ctrl+- change it for one window only", size, cx));
        // A sample in the terminal font at its real size.
        let px = (cx.config.font.size * s).clamp(8.0 * s, 30.0 * s);
        let sample = ui::col()
            .pad(14.0 * s, 10.0 * s)
            .gap(4.0 * s)
            .radius(8.0 * s)
            .bg(ui::rgb(t.term_bg))
            .border(1.0, t.panel_border)
            .child(ui::text("beacon> cargo build --release", px, ui::rgb(t.term_fg)).font(Font::Mono).truncate())
            .child(ui::text("0O 1lI| {}[]() -> => != <= \u{11f}\u{15f}\u{131} \u{65e5}\u{672c}\u{8a9e}", px, t.accent).font(Font::Mono).truncate());
        let height = px * 2.7 + 34.0 * s;
        rows.push((height, ui::col().h(height).child(sample)));
        rows.push(Self::heading("Interface", cx));
        self.font_choice(FontSlot::Interface, "Font", "Used for tabs, menus and this dialog", &mut rows, cx);
        rows
    }

    fn terminal(&mut self, cx: &Cx<'_>) -> Vec<(f32, El)> {
        let s = cx.s;
        let shell = self.field(Field::Shell, 300.0 * s, "the system's shell", cx);
        let persist = self.toggle(Toggle::Persist, cx.config.session.persist, cx);
        let agent = self.field(Field::AgentCommand, 300.0 * s, "the default agent", cx);
        let repo = self.field(Field::AgentRepo, 300.0 * s, "where Beacon was started", cx);
        vec![
            Self::heading("Shell", cx),
            Self::setting("Command", "The program each new tab and pane starts", shell, cx),
            Self::heading("Sessions", cx),
            Self::setting("Keep shells running", "Closing the window leaves shells running; the next window brings them back", persist, cx),
            Self::setting("", "Applies to windows opened from now on. Closing a tab or pane still ends its shell", El::default(), cx),
            Self::heading("Agents", cx),
            Self::setting("Agent command", "What a new agent runs, in a git worktree of its own", agent, cx),
            Self::setting("Repository", "The repository new agents work on, when started from the window", repo, cx),
        ]
    }

    fn keys(&mut self, cx: &Cx<'_>) -> Vec<(f32, El)> {
        let (s, t) = (cx.s, cx.theme);
        let reset = self.button(Ctl::KeysReset, "Restore the built-in shortcuts", cx);
        let mut rows = vec![(44.0 * s, ui::row().h(44.0 * s).child(ui::text("Click + and press the keys to add a shortcut. \u{00d7} removes one.", 12.0 * s, t.text_dim).truncate()).child(ui::spacer()).child(reset))];
        for (n, (name, action)) in keys::actions().enumerate() {
            let mut line = ui::row().h(38.0 * s).gap(6.0 * s).child(ui::text(action_label(name), 13.0 * s, t.text)).child(ui::spacer());
            for (b, binding) in cx.bindings.iter().enumerate().filter(|(_, b)| b.action == action) {
                let remove = ui::row().id(self.id(Ctl::KeyRemove(b))).w(18.0 * s).h(18.0 * s).center().radius(4.0 * s).hover_bg(t.hover_strong).hover_fg(t.text).child(ui::text("\u{E711}", 7.5 * s, t.text_dim).font(Font::Icons));
                line = line.child(ui::row().h(24.0 * s).pad(8.0 * s, 0.0).gap(6.0 * s).radius(5.0 * s).bg(t.hover).border(1.0, t.panel_border).child(ui::text(binding.label.as_str(), 11.5 * s, t.text)).child(remove));
            }
            line = line.child(if self.recording == Some(n) {
                ui::row().id(self.id(Ctl::KeyAdd(n))).h(24.0 * s).pad(10.0 * s, 0.0).radius(5.0 * s).bg(t.selected).border(1.0, t.accent).child(ui::text("Press keys\u{2026} Esc cancels", 11.5 * s, t.text))
            } else {
                self.icon_button(Ctl::KeyAdd(n), "\u{E710}", cx)
            });
            rows.push((38.0 * s, line));
        }
        rows
    }

    /// Lay the dialog out for this frame. Element ids in the result are
    /// only good until the next call.
    pub fn tree(&mut self, cx: &Cx<'_>) -> El {
        let (s, t) = (cx.s, cx.theme);
        self.hits.clear();
        let scrim = self.id(Ctl::Scrim);
        let panel_id = self.id(Ctl::Panel);
        let width = (860.0 * s).min(cx.window.0 - 24.0 * s).max(320.0 * s);
        let height = (640.0 * s).min(cx.window.1 - 64.0 * s).max(200.0 * s);

        let mut side = ui::col().w(176.0 * s).pad(10.0 * s, 12.0 * s).gap(2.0 * s);
        for (page, label, glyph) in PAGES {
            let on = page == self.page;
            let mut item = ui::row().id(self.id(Ctl::Page(page))).h(34.0 * s).pad(10.0 * s, 0.0).gap(11.0 * s).radius(6.0 * s).child(ui::text(glyph, 13.0 * s, if on { t.accent } else { t.text_dim }).font(Font::Icons)).child(ui::text(label, 13.0 * s, if on { t.text } else { t.text_dim }));
            item = if on { item.bg(t.selected) } else { item.hover_bg(t.hover).hover_fg(t.text) };
            side = side.child(item);
        }

        self.popup_row = None;
        let rows = match self.page {
            Page::Appearance => self.appearance(cx),
            Page::Colors => self.colors(cx),
            Page::Text => self.text(cx),
            Page::Terminal => self.terminal(cx),
            Page::Keys => self.keys(cx),
        };
        // Show the rows that fit, starting at the scroll position.
        let room = height - 52.0 * s - 34.0 * s - 26.0 * s;
        let total: f32 = rows.iter().map(|(h, _)| h).sum();
        if total <= room {
            self.scroll = 0;
        }
        // Never scroll further than needed to show the last row.
        let mut last_start = rows.len();
        let mut tail = 0.0;
        while last_start > 0 && tail + rows[last_start - 1].0 <= room {
            tail += rows[last_start - 1].0;
            last_start -= 1;
        }
        self.scroll = self.scroll.min(last_start);
        // A picker or list that was just opened is brought into view,
        // with the row it belongs to above it.
        if std::mem::take(&mut self.reveal)
            && let Some(popup) = self.popup_row
        {
            self.scroll = self.scroll.min(popup.saturating_sub(1));
            while self.scroll + 1 < popup && rows[self.scroll..=popup].iter().map(|(h, _)| h).sum::<f32>() > room {
                self.scroll += 1;
            }
        }
        let (mut used, mut shown, count) = (0.0, 0, rows.len());
        let mut content = ui::col().grow().pad(22.0 * s, 10.0 * s);
        for (h, row) in rows.into_iter().skip(self.scroll) {
            if used + h > room && shown > 0 {
                break;
            }
            used += h;
            shown += 1;
            content = content.child(row);
        }
        let more = self.scroll + shown < count;
        let position = if self.scroll > 0 || more { format!("{}\u{2013}{} of {} \u{2014} scroll for more", self.scroll + 1, self.scroll + shown, count) } else { String::new() };

        let title = PAGES.iter().find(|(p, ..)| *p == self.page).map_or("", |(_, label, _)| label);
        let close = ui::row().id(self.id(Ctl::Close)).w(30.0 * s).h(30.0 * s).center().radius(6.0 * s).hover_bg(t.hover_strong).hover_fg(t.text).child(ui::text("\u{E8BB}", 10.0 * s, t.text_dim).font(Font::Icons));
        let header = ui::row().h(52.0 * s).pad(22.0 * s, 0.0).child(ui::text(title, 16.0 * s, t.text).bold()).child(ui::spacer()).child(close);
        let footer = ui::row().h(34.0 * s).pad(22.0 * s, 0.0).gap(12.0 * s).child(ui::text("Saved automatically to", 11.0 * s, t.text_dim)).child(ui::text(cx.file, 11.0 * s, t.text_dim).font(Font::Mono).truncate()).child(ui::spacer()).child(ui::text(position, 11.0 * s, t.text_dim));

        let line = || El::default().bg(t.panel_border);
        let brand = ui::row().h(52.0 * s).pad(20.0 * s, 0.0).gap(10.0 * s).child(ui::text("\u{E713}", 14.0 * s, t.accent).font(Font::Icons)).child(ui::text("Settings", 14.0 * s, t.text).bold());
        let left = ui::col().bg(ui::rgba(0x000000, 0.18)).child(brand).child(line().h(1.0)).child(side.grow());
        let right = ui::col().grow().child(header).child(line().h(1.0)).child(content).child(line().h(1.0)).child(footer);
        let panel = ui::row().id(panel_id).w(width).h(height).radius(12.0 * s).bg(t.panel).border(1.0, t.panel_border).child(left.fill_h()).child(line().w(1.0).fill_h()).child(right.fill_h());
        ui::col().id(scrim).align_center().bg(t.scrim).child(El::default().h(48.0 * s)).child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog laid out in a window, driven as the mouse and keyboard would.
    struct Rig {
        st: Settings,
        config: Config,
        theme: Theme,
        bindings: Vec<Binding>,
        mono: Vec<String>,
        all: Vec<String>,
        fonts: Fonts,
        glyphs: beacon_render::Glyphs,
        frame: Frame,
    }

    macro_rules! cx {
        ($r:ident) => {
            Cx { s: 1.0, theme: &$r.theme, config: &$r.config, window: (1200.0, 780.0), bindings: &$r.bindings, mono_fonts: &$r.mono, all_fonts: &$r.all, fonts: &$r.fonts, file: "config.toml" }
        };
    }

    impl Rig {
        fn new() -> Self {
            let config = Config::default();
            let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let mut rig = Rig {
                st: Settings::new(),
                theme: config.theme(),
                bindings: keys::Keymap::new(&config.keys).0.bindings(),
                config,
                mono: names(&["Cascadia Mono", "Consolas", "Courier New"]),
                all: names(&["Arial", "Cascadia Mono", "Consolas", "Courier New", "Segoe UI"]),
                fonts: Fonts::platform_default(),
                glyphs: beacon_render::Glyphs::new(16.0, Fonts::platform_default()),
                frame: Frame::default(),
            };
            rig.layout();
            rig
        }

        fn layout(&mut self) {
            let tree = self.st.tree(&cx!(self));
            self.frame = ui::render(&tree, (1200.0, 780.0), None, &mut self.glyphs, &mut Vec::new());
        }

        /// Where a control is, as a fraction across it and half way down.
        fn point(&self, ctl: Ctl, across: f32) -> (f32, f32) {
            let rect = self.st.id_of(ctl).and_then(|id| self.frame.rect(id)).unwrap_or_else(|| panic!("{ctl:?} is not on the page"));
            (rect.x + rect.w * across, rect.y + rect.h / 2.0)
        }

        /// Whether a control is in view.
        fn shown(&self, ctl: Ctl) -> bool {
            self.st.id_of(ctl).and_then(|id| self.frame.rect(id)).is_some()
        }

        fn click(&mut self, ctl: Ctl) -> Vec<Edit> {
            let at = self.point(ctl, 0.5);
            let edits = self.st.press(&self.frame, at, &cx!(self));
            self.st.release();
            self.layout();
            edits
        }

        fn key(&mut self, code: Option<KeyCode>, mods: ModifiersState, edit: Option<EditKey>, text: Option<&str>) -> Vec<Edit> {
            let edits = self.st.key(code, mods, edit, text, &cx!(self));
            self.layout();
            edits
        }

        fn type_text(&mut self, text: &str) {
            assert!(self.key(None, ModifiersState::empty(), None, Some(text)).is_empty());
        }
    }

    #[test]
    fn clicking_and_dragging_controls_edits_the_settings() {
        let mut rig = Rig::new();
        assert_eq!(rig.click(Ctl::Toggle(Toggle::Shader)), vec![set(&["window", "shader"], true)]);
        assert_eq!(rig.click(Ctl::Backdrop(Backdrop::Acrylic)), vec![set(&["window", "backdrop"], "acrylic")]);

        // Press the middle of the opacity slider, then drag past its right end.
        let middle = rig.point(Ctl::Slider(Slider::Opacity), 0.5);
        assert_eq!(rig.st.press(&rig.frame, middle, &cx!(rig)), vec![set(&["window", "opacity"], 0.6)]);
        assert!(rig.st.dragging());
        assert_eq!(rig.st.drag(&rig.frame, (middle.0 + 500.0, middle.1 + 90.0), &cx!(rig)), vec![set(&["window", "opacity"], 1.0)]);
        rig.st.release();
        assert!(rig.st.drag(&rig.frame, middle, &cx!(rig)).is_empty(), "nothing moves once the button is up");

        // A text field: click, type, Enter saves; Escape drops what was typed.
        assert!(rig.click(Ctl::Field(Field::ShaderFile)).is_empty());
        rig.type_text("glow.glsl");
        assert_eq!(rig.key(None, ModifiersState::empty(), Some(EditKey::Enter), None), vec![set(&["window", "shader-file"], "glow.glsl")]);
        rig.click(Ctl::Field(Field::ShaderFile));
        rig.type_text("x");
        assert!(rig.key(None, ModifiersState::empty(), Some(EditKey::Escape), None).is_empty());
        assert!(!rig.st.closed, "the first Escape only leaves the field");
        rig.key(None, ModifiersState::empty(), Some(EditKey::Escape), None);
        assert!(rig.st.closed);
    }

    #[test]
    fn colours_are_picked_typed_and_reset() {
        let mut rig = Rig::new();
        rig.click(Ctl::Page(Page::Colors));
        assert!(!rig.shown(Ctl::Hue(0)), "no picker until a swatch is clicked");
        assert!(rig.click(Ctl::Swatch(3)).is_empty());
        assert_eq!(rig.click(Ctl::Hue(0)), vec![set(&["theme", "accent"], format!("#{:06x}", hsv_to_rgb(0.0, rig.st.hsv[1], rig.st.hsv[2])))]);
        assert_eq!(rig.click(Ctl::Shade(SHADE_COLS - 1, 0)), vec![set(&["theme", "accent"], "#ff0000")]);

        rig.click(Ctl::Field(Field::Color(0)));
        for _ in 0..7 {
            rig.key(None, ModifiersState::empty(), Some(EditKey::Backspace), None);
        }
        rig.type_text("#102030");
        // Clicking elsewhere saves the field.
        assert_eq!(rig.click(Ctl::Panel), vec![set(&["theme", "background"], "#102030")]);

        assert!(!rig.shown(Ctl::ColorReset(0)), "nothing to reset while the file sets no colour");
        rig.config = Config::parse("[theme]\nbackground = \"#102030\"\n").unwrap();
        rig.layout();
        assert_eq!(rig.click(Ctl::ColorReset(0)), vec![unset(&["theme", "background"])]);
    }

    #[test]
    fn fonts_are_chosen_from_a_filtered_list() {
        let mut rig = Rig::new();
        rig.click(Ctl::Page(Page::Text));
        rig.click(Ctl::FontOpen(FontSlot::Terminal));
        rig.type_text("co");
        // "Consolas" and "Courier New" match; Down then Enter takes the second.
        rig.key(None, ModifiersState::empty(), Some(EditKey::Down), None);
        assert_eq!(rig.key(None, ModifiersState::empty(), Some(EditKey::Enter), None), vec![set(&["font", "family"], "Courier New")]);
        assert!(!rig.shown(Ctl::FontPick(0)), "the list closed");

        // The interface list opens below the fold and is scrolled into view.
        rig.click(Ctl::FontOpen(FontSlot::Interface));
        assert!(rig.shown(Ctl::FontOpen(FontSlot::Interface)) && rig.shown(Ctl::FontPick(0)));
        assert_eq!(rig.click(Ctl::FontPick(4)), vec![set(&["font", "ui-family"], "Segoe UI")], "the interface list offers every font");
        assert_eq!(rig.click(Ctl::Step(Slider::FontSize, 1)), vec![set(&["font", "size"], 17.0)]);
    }

    #[test]
    fn shortcuts_are_recorded_and_removed() {
        let mut rig = Rig::new();
        rig.click(Ctl::Page(Page::Keys));
        let new_tab = keys::actions().position(|(name, _)| name == "new-tab").unwrap();
        let (ctrl_alt, ctrl_shift) = (ModifiersState::CONTROL | ModifiersState::ALT, ModifiersState::CONTROL | ModifiersState::SHIFT);

        rig.click(Ctl::KeyAdd(new_tab));
        assert!(rig.st.recording());
        assert!(rig.key(Some(KeyCode::ControlLeft), ModifiersState::CONTROL, None, None).is_empty(), "a modifier alone is not a shortcut");
        assert!(rig.key(Some(KeyCode::KeyT), ModifiersState::empty(), None, Some("t")).is_empty(), "nor is a plain letter");
        assert!(rig.st.recording());
        assert_eq!(rig.key(Some(KeyCode::KeyT), ctrl_alt, None, None), vec![set(&["keys", "ctrl+alt+t"], "new-tab")]);
        assert!(!rig.st.recording());

        // Recording the built-in shortcut again needs no entry in the file.
        rig.click(Ctl::KeyAdd(new_tab));
        assert_eq!(rig.key(Some(KeyCode::KeyT), ctrl_shift, None, None), vec![unset(&["keys", "ctrl+shift+t"])]);
        // Escape stops recording without closing the dialog.
        rig.click(Ctl::KeyAdd(new_tab));
        rig.key(Some(KeyCode::Escape), ModifiersState::empty(), Some(EditKey::Escape), None);
        assert!(!rig.st.recording() && !rig.st.closed);

        // Removing a built-in shortcut switches it off; removing an added one deletes it.
        let builtin = rig.bindings.iter().position(|b| b.label == "Ctrl+Shift+T").unwrap();
        assert_eq!(rig.click(Ctl::KeyRemove(builtin)), vec![set(&["keys", "ctrl+shift+t"], "none")]);
        rig.config = Config::parse("[keys]\n\"ctrl+alt+t\" = \"new-tab\"\n").unwrap();
        rig.bindings = keys::Keymap::new(&rig.config.keys).0.bindings();
        rig.layout();
        let added = rig.bindings.iter().position(|b| b.label == "Ctrl+Alt+T").unwrap();
        assert_eq!(rig.click(Ctl::KeyRemove(added)), vec![unset(&["keys", "ctrl+alt+t"])]);
        assert_eq!(rig.click(Ctl::KeysReset), vec![unset(&["keys"])]);
    }

    #[test]
    fn pages_taller_than_the_dialog_scroll_to_their_last_row() {
        let mut rig = Rig::new();
        rig.click(Ctl::Page(Page::Keys));
        let last = keys::actions().count() - 1;
        assert!(!rig.shown(Ctl::KeyAdd(last)), "the last action starts out of view");
        for _ in 0..40 {
            rig.st.wheel(-3.0, &cx!(rig));
            rig.layout();
        }
        assert!(rig.shown(Ctl::KeyAdd(last)));
        assert!(rig.shown(Ctl::KeyAdd(last - 3)), "and the page stays full");
        rig.click(Ctl::Close);
        assert!(rig.st.closed);
    }

    #[test]
    fn colours_convert_both_ways() {
        for rgb in [0x000000, 0xffffff, 0x82aaff, 0xe5484d, 0x0b1020, 0x00ff00, 0x123456] {
            let [h, s, v] = rgb_to_hsv(rgb);
            let back = hsv_to_rgb(h, s, v);
            for shift in [16, 8, 0] {
                assert!((((rgb >> shift) & 255) as i32 - ((back >> shift) & 255) as i32).abs() <= 1, "{rgb:06x} came back as {back:06x}");
            }
        }
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), 0xff0000);
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), 0x00ff00);
        assert_eq!(hsv_to_rgb(240.0, 1.0, 0.5), 0x000080);
    }

    #[test]
    fn edits_change_the_file_and_keep_the_rest() {
        let file = "# my settings\nshell = \"pwsh.exe\"\n\n[window]\nopacity = 0.9 # see-through\npadding = 4\n\n[keys]\n\"alt+left\" = \"none\"\n";
        let out = apply(file, &[set(&["window", "opacity"], 0.5), set(&["font", "size"], 18.0), set(&["keys", "ctrl+alt+t"], "new-tab"), unset(&["window", "padding"]), unset(&["theme", "accent"])]).unwrap();
        assert!(out.starts_with("# my settings\nshell = \"pwsh.exe\"\n"), "{out}");
        assert!(out.contains("opacity = 0.5 # see-through\n"), "{out}");
        assert!(!out.contains("padding"), "{out}");
        assert!(out.contains("[font]\nsize = 18.0\n"), "{out}");
        assert!(out.contains("\"ctrl+alt+t\" = \"new-tab\"") && out.contains("\"alt+left\" = \"none\""), "{out}");
        assert!(!out.contains("theme"), "removing from a missing table adds nothing: {out}");
        let config = Config::parse(&out).unwrap();
        assert_eq!((config.window.opacity, config.font.size, config.keys.len()), (0.5, 18.0, 2));

        assert_eq!(apply("", &[set(&["session", "persist"], true)]).unwrap(), "[session]\npersist = true\n");
        assert_eq!(apply("[keys]\na = \"b\"\n", &[unset(&["keys"])]).unwrap(), "");
        assert!(apply("window = 3\n", &[set(&["window", "opacity"], 0.5)]).is_err(), "not a table");
        assert!(apply("shell = \n", &[set(&["shell"], "x")]).is_err(), "a broken file is left alone");
    }

    #[test]
    fn hex_colours_parse_strictly() {
        assert_eq!(parse_hex("#1a2B3c"), Some(0x1a2b3c));
        assert_eq!(parse_hex(" 82aaff "), Some(0x82aaff));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#gggggg"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn sliders_snap_and_stay_in_range() {
        assert_eq!(Slider::Opacity.edit(0.853), set(&["window", "opacity"], 0.85));
        assert_eq!(Slider::Opacity.edit(0.0), set(&["window", "opacity"], 0.2), "never fully invisible");
        assert_eq!(Slider::Opacity.edit(7.0), set(&["window", "opacity"], 1.0));
        assert_eq!(Slider::Padding.edit(12.4), set(&["window", "padding"], 12.0));
        assert_eq!(Slider::FontSize.edit(15.3), set(&["font", "size"], 15.5));
    }

    #[test]
    fn action_names_read_as_labels() {
        assert_eq!(action_label("focus-left"), "Focus left");
        assert_eq!(action_label("quit"), "Quit");
    }
}
