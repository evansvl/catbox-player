//! The look of the player as text, in the manner of Hyprland's config.
//!
//! Looks are passed around between people, so nothing here can run a program,
//! open an address or name a file outside the folder with looks, and every
//! number has limits that keep the window usable.

use std::collections::HashMap;
use std::ops::RangeInclusive;

/// Longer files are not looks.
pub const MAX_LENGTH: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

/// One color, or a gradient of several.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub colors: Vec<Rgba>,
    pub degrees: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accent {
    Fixed(Rgba),
    /// The most vivid color of the cover, or this one without a cover.
    Cover(Rgba),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wallpaper {
    None,
    Cover,
    /// A picture in the folder with looks.
    File(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blur {
    None,
    Acrylic,
    Mica,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corners {
    Round,
    Small,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlbumTitles {
    Left,
    Center,
    Right,
    None,
}

/// Where the mini player shows the lyrics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MiniLyrics {
    /// Under the title, in place of the artist.
    Title,
    /// In a part of their own.
    Below,
    None,
}

/// How the next line comes in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    None,
    Fade,
    Rise,
    Wipe,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    /// Left for the cover, top for the progress.
    Start,
    End,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MiniButtons {
    Always,
    Hover,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MiniBackground {
    /// The one of the other small windows.
    Auto,
    Cover,
    Fill(Fill),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mini {
    pub width: f32,
    /// Without the lyrics below.
    pub height: f32,
    pub lyrics: MiniLyrics,
    pub lyrics_lines: u8,
    pub lyrics_size: f32,
    pub lyrics_align: Align,
    pub lyrics_effect: Effect,
    pub cover: Side,
    pub buttons: MiniButtons,
    pub progress: Side,
    pub background: MiniBackground,
    pub on_top: bool,
}

/// What only the player on the phone has. Its colors are those above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phone {
    /// How round everything is: 0 for not at all, 1 for the usual.
    pub corners: f32,
    /// 1 for the size chosen in Android.
    pub text_size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
    SeekForward,
    SeekBack,
    VolumeUp,
    VolumeDown,
    Shuffle,
    Repeat,
    Like,
    Search,
    Lyrics,
    Customize,
    Sound,
    Sync,
    AllMusic,
    Liked,
    Queue,
    Maximize,
    Minimize,
    Mini,
    FullScreen,
    Statistics,
    Settings,
    Close,
    Quit,
}

const ACTIONS: [(&str, Action); 26] = [
    ("play-pause", Action::PlayPause),
    ("next", Action::Next),
    ("previous", Action::Previous),
    ("seek-forward", Action::SeekForward),
    ("seek-back", Action::SeekBack),
    ("volume-up", Action::VolumeUp),
    ("volume-down", Action::VolumeDown),
    ("shuffle", Action::Shuffle),
    ("repeat", Action::Repeat),
    ("like", Action::Like),
    ("search", Action::Search),
    ("lyrics", Action::Lyrics),
    ("customize", Action::Customize),
    ("sound", Action::Sound),
    ("sync", Action::Sync),
    ("all-music", Action::AllMusic),
    ("liked", Action::Liked),
    ("queue", Action::Queue),
    ("maximize", Action::Maximize),
    ("minimize", Action::Minimize),
    ("mini", Action::Mini),
    ("full-screen", Action::FullScreen),
    ("statistics", Action::Statistics),
    ("settings", Action::Settings),
    ("close", Action::Close),
    ("quit", Action::Quit),
];

const DEFAULT_KEYS: &str = "
bind = , space, play-pause
bind = CTRL, right, next
bind = CTRL, left, previous
bind = , right, seek-forward
bind = , left, seek-back
bind = CTRL, up, volume-up
bind = CTRL, down, volume-down
bind = CTRL, F, search
bind = CTRL, L, lyrics
bind = CTRL, comma, customize
bind = CTRL, E, sound
bind = CTRL, M, mini
bind = CTRL, Q, quit
bind = , F11, full-screen
";

/// Keys that have names; the rest are written as the character they type.
const NAMED_KEYS: [&str; 26] = [
    "space",
    "comma",
    "left",
    "right",
    "up",
    "down",
    "tab",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Lower case, or one of the names above.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub background: Fill,
    pub title_bar: Fill,
    pub list: Fill,
    pub panel: Fill,
    pub player: Fill,
    pub border: Fill,
    pub popup: Rgba,
    pub raised: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    pub faint: Rgba,
    pub error: Rgba,
    pub accent: Accent,

    pub blur: Blur,
    /// None to choose what suits the blur, see `window_opacity`.
    pub opacity: Option<f32>,
    pub corners: Corners,
    pub wallpaper: Wallpaper,
    pub wallpaper_blur: f32,
    pub wallpaper_opacity: f32,

    /// Empty for the system's own.
    pub font: String,
    pub font_size: f32,
    pub lyrics_size: f32,

    pub gap: f32,
    pub rounding: f32,
    pub border_width: f32,
    pub row_height: f32,
    pub row_rounding: f32,
    pub cover_rounding: f32,

    pub player_on_top: bool,
    pub panel_on_left: bool,
    pub panel_width: f32,
    pub album_titles: AlbumTitles,

    pub fade: f32,
    pub lyrics_scroll: f32,

    pub mini: Mini,
    pub phone: Phone,

    pub keys: HashMap<Shortcut, Action>,
}

impl Default for Style {
    fn default() -> Self {
        let mut style = Self {
            background: solid(0x111215),
            title_bar: solid(0x18191d),
            list: Fill {
                colors: vec![Rgba(0, 0, 0, 0)],
                degrees: 0.0,
            },
            panel: solid(0x15161a),
            player: solid(0x18191d),
            border: solid(0x292a31),
            popup: rgb(0x18191d),
            raised: rgb(0x24252b),
            line: rgb(0x292a31),
            text: rgb(0xe4e4e8),
            dim: rgb(0x9698a3),
            faint: rgb(0x747682),
            error: rgb(0xf2777a),
            accent: Accent::Fixed(rgb(0xf2b544)),
            blur: Blur::None,
            opacity: None,
            corners: Corners::Round,
            wallpaper: Wallpaper::None,
            wallpaper_blur: 30.0,
            wallpaper_opacity: 0.35,
            font: String::new(),
            font_size: 13.0,
            lyrics_size: 14.0,
            gap: 0.0,
            rounding: 0.0,
            border_width: 0.0,
            row_height: 29.0,
            row_rounding: 0.0,
            cover_rounding: 4.0,
            player_on_top: false,
            panel_on_left: false,
            panel_width: 320.0,
            album_titles: AlbumTitles::Right,
            fade: 120.0,
            lyrics_scroll: 250.0,
            mini: Mini {
                width: 380.0,
                height: 84.0,
                lyrics: MiniLyrics::Title,
                lyrics_lines: 1,
                lyrics_size: 15.0,
                lyrics_align: Align::Center,
                lyrics_effect: Effect::Rise,
                cover: Side::Start,
                buttons: MiniButtons::Always,
                progress: Side::End,
                background: MiniBackground::Auto,
                on_top: true,
            },
            phone: Phone {
                corners: 1.0,
                text_size: 1.0,
            },
            keys: HashMap::new(),
        };
        for line in DEFAULT_KEYS.lines().filter(|l| !l.is_empty()) {
            let (_, value) = line.split_once('=').unwrap_or_default();
            if let Ok((shortcut, action)) = bind(value) {
                style.keys.insert(shortcut, action);
            }
        }
        style
    }
}

fn rgb(hex: u32) -> Rgba {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgba(r, g, b, 255)
}

fn solid(hex: u32) -> Fill {
    Fill {
        colors: vec![rgb(hex)],
        degrees: 0.0,
    }
}

impl Fill {
    pub fn first(&self) -> Rgba {
        self.colors[0]
    }
}

impl Style {
    /// Whether controls should be dark on light.
    pub fn is_light(&self) -> bool {
        let Rgba(r, g, b, _) = self.popup;
        (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10 > 140
    }

    /// How much of the colors of the window is left, and the rest shows what
    /// is behind. Unless the look says it, a blur gets as much as it needs to be
    /// seen; looks made for one have a background that is transparent already.
    pub fn window_opacity(&self) -> f32 {
        let opaque = self.background.colors.iter().all(|c| c.3 == 255);
        let usual = match self.blur {
            Blur::Acrylic if cfg!(windows) && opaque => 0.7,
            // Only the faint colors of the desktop picture.
            Blur::Mica if cfg!(windows) && opaque => 0.35,
            _ => 1.0,
        };
        self.opacity.unwrap_or(usual)
    }

    /// Reads a look. Lines that make no sense are skipped and reported, and
    /// anything not mentioned stays as it is by default.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut style = Self::default();
        let mut problems = Vec::new();
        let mut variables: Vec<(String, String)> = Vec::new();
        let mut section: Option<(String, usize)> = None;
        for (number, line) in (1..).zip(text.lines()) {
            let line = without_comment(line).trim();
            let result = if line.is_empty() {
                Ok(())
            } else if line == "}" {
                section
                    .take()
                    .map(drop)
                    .ok_or_else(|| "there is no section to close".to_owned())
            } else if let Some(name) = line.strip_suffix('{') {
                match section.replace((name.trim().to_lowercase(), number)) {
                    None => Ok(()),
                    Some((open, _)) => Err(format!("section \"{open}\" is not closed")),
                }
            } else if let Some((name, value)) = line.split_once('=') {
                let (name, value) = (name.trim(), expand(value.trim(), &variables));
                if let Some(name) = name.strip_prefix('$') {
                    variables.retain(|(known, _)| known != name);
                    variables.push((name.to_owned(), value));
                    // So that $text does not take the start of $text-dim.
                    variables.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
                    Ok(())
                } else {
                    let section = section.as_ref().map_or("", |(name, _)| name);
                    style.set(section, &name.to_lowercase(), &value)
                }
            } else {
                Err("expected \"name = value\"".to_owned())
            };
            if let Err(problem) = result {
                problems.push(format!("Line {number}: {problem}"));
            }
        }
        if let Some((name, number)) = section {
            problems.push(format!("Line {number}: section \"{name}\" is not closed"));
        }
        (style, problems)
    }

    fn set(&mut self, section: &str, name: &str, value: &str) -> Result<(), String> {
        match (section, name) {
            ("colors", "background") => self.background = fill(value)?,
            ("colors", "title-bar") => self.title_bar = fill(value)?,
            ("colors", "list") => self.list = fill(value)?,
            ("colors", "panel") => self.panel = fill(value)?,
            ("colors", "player") => self.player = fill(value)?,
            ("colors", "border") => self.border = fill(value)?,
            ("colors", "popup") => {
                // Text on it has to stay readable whatever is behind.
                let Rgba(r, g, b, _) = color(value)?;
                self.popup = Rgba(r, g, b, 255);
            }
            ("colors", "raised") => self.raised = color(value)?,
            ("colors", "line") => self.line = color(value)?,
            ("colors", "text") => self.text = color(value)?,
            ("colors", "dim") => self.dim = color(value)?,
            ("colors", "faint") => self.faint = color(value)?,
            ("colors", "error") => self.error = color(value)?,
            ("colors", "accent") => {
                self.accent = match value.strip_prefix("cover") {
                    Some("") => Accent::Cover(rgb(0xf2b544)),
                    Some(rest) => Accent::Cover(color(rest.trim())?),
                    None => Accent::Fixed(color(value)?),
                }
            }
            ("window", "blur") => {
                self.blur = one_of(
                    value,
                    &[
                        ("none", Blur::None),
                        ("acrylic", Blur::Acrylic),
                        ("mica", Blur::Mica),
                    ],
                )?
            }
            ("window", "opacity") => {
                self.opacity = match value {
                    "auto" => None,
                    _ => Some(number(value, 0.0..=1.0)?),
                }
            }
            ("window", "corners") => {
                self.corners = one_of(
                    value,
                    &[
                        ("round", Corners::Round),
                        ("small", Corners::Small),
                        ("square", Corners::Square),
                    ],
                )?
            }
            ("wallpaper", "image") => {
                self.wallpaper = match value {
                    "none" => Wallpaper::None,
                    "cover" => Wallpaper::Cover,
                    name if is_picture_name(name) => Wallpaper::File(name.to_owned()),
                    _ => {
                        return Err("expected none, cover, or the name of a jpg, png or webp \
                                    file in the folder with looks"
                            .into());
                    }
                }
            }
            ("wallpaper", "blur") => self.wallpaper_blur = number(value, 0.0..=100.0)?,
            ("wallpaper", "opacity") => self.wallpaper_opacity = number(value, 0.0..=1.0)?,
            ("font", "family") => self.font = value.trim_matches('"').to_owned(),
            ("font", "size") => self.font_size = number(value, 10.0..=20.0)?,
            ("font", "lyrics-size") => self.lyrics_size = number(value, 10.0..=36.0)?,
            ("shape", "gap") => self.gap = number(value, 0.0..=32.0)?,
            ("shape", "rounding") => self.rounding = number(value, 0.0..=32.0)?,
            ("shape", "border-width") => self.border_width = number(value, 0.0..=6.0)?,
            ("shape", "row-height") => self.row_height = number(value, 22.0..=60.0)?,
            ("shape", "row-rounding") => self.row_rounding = number(value, 0.0..=30.0)?,
            ("shape", "cover-rounding") => self.cover_rounding = number(value, 0.0..=300.0)?,
            ("layout", "player") => {
                self.player_on_top = one_of(value, &[("top", true), ("bottom", false)])?
            }
            ("layout", "panel") => {
                self.panel_on_left = one_of(value, &[("left", true), ("right", false)])?
            }
            ("layout", "panel-width") => self.panel_width = number(value, 240.0..=560.0)?,
            ("layout", "album-titles") => {
                self.album_titles = one_of(
                    value,
                    &[
                        ("left", AlbumTitles::Left),
                        ("center", AlbumTitles::Center),
                        ("right", AlbumTitles::Right),
                        ("none", AlbumTitles::None),
                    ],
                )?
            }
            ("animation", "fade") => self.fade = number(value, 0.0..=2000.0)?,
            ("animation", "lyrics-scroll") => self.lyrics_scroll = number(value, 0.0..=2000.0)?,
            ("mini", _) => self.mini.set(name, value)?,
            ("phone", "corners") => self.phone.corners = number(value, 0.0..=1.5)?,
            ("phone", "text-size") => self.phone.text_size = number(value, 0.8..=1.3)?,
            ("" | "keys", "bind") => {
                let (shortcut, action) = bind(value)?;
                self.keys.insert(shortcut, action);
            }
            ("" | "keys", "unbind") => {
                let shortcut = shortcut(value)?;
                self.keys
                    .remove(&shortcut)
                    .ok_or("nothing is bound to these keys")?;
            }
            ("", _) => return Err(format!("unknown setting \"{name}\" outside of sections")),
            _ => return Err(format!("unknown setting \"{name}\" in \"{section}\"")),
        }
        Ok(())
    }
}

impl Mini {
    fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        match name {
            "width" => self.width = number(value, 280.0..=900.0)?,
            "height" => self.height = number(value, 84.0..=160.0)?,
            "lyrics" => {
                self.lyrics = one_of(
                    value,
                    &[
                        ("title", MiniLyrics::Title),
                        ("below", MiniLyrics::Below),
                        ("none", MiniLyrics::None),
                    ],
                )?
            }
            "lyrics-lines" => self.lyrics_lines = number(value, 1.0..=7.0)? as u8,
            "lyrics-size" => self.lyrics_size = number(value, 10.0..=36.0)?,
            "lyrics-align" => {
                self.lyrics_align = one_of(
                    value,
                    &[
                        ("left", Align::Left),
                        ("center", Align::Center),
                        ("right", Align::Right),
                    ],
                )?
            }
            "lyrics-effect" => {
                self.lyrics_effect = one_of(
                    value,
                    &[
                        ("none", Effect::None),
                        ("fade", Effect::Fade),
                        ("rise", Effect::Rise),
                        ("wipe", Effect::Wipe),
                    ],
                )?
            }
            "cover" => {
                self.cover = one_of(
                    value,
                    &[
                        ("left", Side::Start),
                        ("right", Side::End),
                        ("none", Side::None),
                    ],
                )?
            }
            "buttons" => {
                self.buttons = one_of(
                    value,
                    &[
                        ("always", MiniButtons::Always),
                        ("hover", MiniButtons::Hover),
                        ("none", MiniButtons::None),
                    ],
                )?
            }
            "progress" => {
                self.progress = one_of(
                    value,
                    &[
                        ("top", Side::Start),
                        ("bottom", Side::End),
                        ("none", Side::None),
                    ],
                )?
            }
            "background" => {
                self.background = match value {
                    "auto" => MiniBackground::Auto,
                    "cover" => MiniBackground::Cover,
                    _ => MiniBackground::Fill(fill(value)?),
                }
            }
            "on-top" => self.on_top = one_of(value, &[("yes", true), ("no", false)])?,
            _ => return Err(format!("unknown setting \"{name}\" in \"mini\"")),
        }
        Ok(())
    }
}

/// `#` also starts colors, so a comment needs a space after it or a line of
/// its own.
fn without_comment(line: &str) -> &str {
    if line.trim_start().starts_with('#') {
        return "";
    }
    let end = line.match_indices('#').find(|(at, _)| {
        line[at + 1..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    });
    end.map_or(line, |(at, _)| &line[..at])
}

/// Puts in the values of variables, which are sorted from the longest name.
fn expand(value: &str, variables: &[(String, String)]) -> String {
    let mut result = String::new();
    let mut rest = value;
    while let Some(at) = rest.find('$') {
        result.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        match variables.iter().find(|(name, _)| rest.starts_with(name)) {
            // Values can be doubled over and over; no real one is this long.
            Some((name, value)) if result.len() < 1000 => {
                result.push_str(value);
                rest = &rest[name.len()..];
            }
            _ => result.push('$'),
        }
    }
    result.push_str(rest);
    result
}

fn number(value: &str, limits: RangeInclusive<f32>) -> Result<f32, String> {
    match value.parse::<f32>() {
        Ok(number) if limits.contains(&number) => Ok(number),
        _ => Err(format!(
            "expected a number from {} to {}, not \"{value}\"",
            limits.start(),
            limits.end()
        )),
    }
}

fn one_of<T: Copy>(value: &str, choices: &[(&str, T)]) -> Result<T, String> {
    let choice = choices.iter().find(|(name, _)| *name == value);
    choice.map(|(_, choice)| *choice).ok_or_else(|| {
        let names: Vec<_> = choices.iter().map(|(name, _)| *name).collect();
        format!("expected {}, not \"{value}\"", names.join(" or "))
    })
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(rrggbb)` or `rgba(rrggbbaa)`.
fn color(value: &str) -> Result<Rgba, String> {
    let wrong = || format!("\"{value}\" is not a color like #f2b544 or rgba(f2b544ff)");
    let inside = |name: &str| value.strip_prefix(name)?.strip_suffix(')').map(str::trim);
    let (digits, lengths): (_, &[usize]) = if let Some(digits) = value.strip_prefix('#') {
        (digits, &[3, 6, 8])
    } else if let Some(digits) = inside("rgba(") {
        (digits, &[8])
    } else if let Some(digits) = inside("rgb(") {
        (digits, &[6])
    } else {
        return Err(wrong());
    };
    if !lengths.contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(wrong());
    }
    let digits = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        _ => digits.to_owned(),
    };
    let number = u32::from_str_radix(&digits, 16).map_err(|_| wrong())?;
    Ok(match digits.len() {
        8 => {
            let [r, g, b, a] = number.to_be_bytes();
            Rgba(r, g, b, a)
        }
        _ => rgb(number),
    })
}

/// Colors, and for a gradient an angle such as `45deg`.
fn fill(value: &str) -> Result<Fill, String> {
    let mut fill = Fill {
        colors: Vec::new(),
        degrees: 0.0,
    };
    for word in value.split_whitespace() {
        match word.strip_suffix("deg") {
            Some(degrees) => fill.degrees = number(degrees, -360.0..=360.0)?,
            None => fill.colors.push(color(word)?),
        }
    }
    match fill.colors.len() {
        0 => Err("expected a color".into()),
        1..=3 => Ok(fill),
        _ => Err("a gradient has up to 3 colors".into()),
    }
}

/// Only a bare name: a path could lead to another computer.
fn is_picture_name(name: &str) -> bool {
    let plain = !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0']);
    let lower = name.to_lowercase();
    plain
        && [".jpg", ".jpeg", ".png", ".webp"]
            .iter()
            .any(|e| lower.ends_with(e))
}

/// `CTRL SHIFT, F, search`
fn bind(value: &str) -> Result<(Shortcut, Action), String> {
    let (keys, action) = value
        .rsplit_once(',')
        .ok_or("expected \"bind = CTRL, F, search\"")?;
    let action = action.trim();
    let known = ACTIONS.iter().find(|(name, _)| *name == action);
    let (_, action) = known.ok_or_else(|| format!("unknown action \"{action}\""))?;
    Ok((shortcut(keys)?, *action))
}

fn shortcut(value: &str) -> Result<Shortcut, String> {
    let (modifiers, key) = value
        .split_once(',')
        .ok_or("expected modifiers, a comma and a key, such as \"CTRL, F\"")?;
    let mut shortcut = Shortcut {
        key: key.trim().to_lowercase(),
        ..Shortcut::default()
    };
    let key = shortcut.key.as_str();
    if key.chars().count() != 1 && !NAMED_KEYS.contains(&key) {
        return Err(format!("unknown key \"{key}\""));
    }
    for modifier in modifiers.split([' ', '+']).filter(|m| !m.is_empty()) {
        match modifier.to_lowercase().as_str() {
            "ctrl" | "control" => shortcut.ctrl = true,
            "shift" => shortcut.shift = true,
            "alt" => shortcut.alt = true,
            _ => return Err(format!("unknown modifier \"{modifier}\"")),
        }
    }
    Ok(shortcut)
}

/// The same key in the Latin layout, so that shortcuts work in the Russian one.
pub fn latin(key: char) -> char {
    const RUSSIAN: &str = "йцукенгшщзхъфывапролджэячсмитьбю";
    const LATIN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.";
    let at = RUSSIAN.chars().position(|c| c == key);
    at.and_then(|at| LATIN.chars().nth(at)).unwrap_or(key)
}

/// Changes one setting in the text of a look, and leaves the rest as it is.
pub fn with_setting(text: &str, section: &str, name: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut inside = false;
    let (mut start, mut found) = (None, None);
    for (i, line) in lines.iter().enumerate() {
        let line = without_comment(line).trim();
        if let Some(opened) = line.strip_suffix('{') {
            inside = opened.trim().eq_ignore_ascii_case(section);
            if inside {
                start = Some(i);
            }
        } else if line == "}" {
            inside = false;
        } else if inside
            && let Some((known, _)) = line.split_once('=')
            && known.trim().eq_ignore_ascii_case(name)
        {
            // The last one is the one that counts.
            found = Some(i);
        }
    }
    let setting = format!("    {name} = {value}");
    match (found, start) {
        (Some(i), _) => lines[i] = setting,
        (None, Some(i)) => lines.insert(i + 1, setting),
        (None, None) => {
            lines.push(format!("\n{section} {{\n{setting}\n}}"));
        }
    }
    lines.join("\n") + "\n"
}

/// The settings for keys belong to the person rather than to the look, so they
/// move along when another look is chosen, unless it brings its own.
pub fn keep_keys(old: &str, new: &str) -> String {
    if has_keys(new) {
        return new.to_owned();
    }
    let keys: Vec<_> = old.lines().filter(|l| is_key(l)).map(str::trim).collect();
    if keys.is_empty() {
        return new.to_owned();
    }
    format!("{}\n\n{}\n", new.trim_end(), keys.join("\n"))
}

pub fn has_keys(text: &str) -> bool {
    text.lines().any(is_key)
}

fn is_key(line: &str) -> bool {
    let name = without_comment(line).split('=').next().unwrap_or_default();
    matches!(name.trim(), "bind" | "unbind")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_everything_the_format_has() {
        let (style, problems) = Style::parse(
            "# A comment\n$main = #abc\n$main-soft = rgba(11223380)\n\
             colors {\n  accent = $main # short\n  raised = $main-soft\n\
             border = rgb(ff0000) #00ff00 45deg\n}\n\
             shape {\n gap = 8\n}\nbind = CTRL SHIFT, Q, close\nunbind = , space\n",
        );
        assert_eq!(problems, [""; 0]);
        assert_eq!(style.accent, Accent::Fixed(Rgba(0xaa, 0xbb, 0xcc, 255)));
        assert_eq!(style.raised, Rgba(0x11, 0x22, 0x33, 0x80));
        assert_eq!((style.border.colors.len(), style.border.degrees), (2, 45.0));
        assert_eq!(style.gap, 8.0);
        let close = shortcut("ctrl+shift, q").unwrap();
        assert_eq!(style.keys.get(&close), Some(&Action::Close));
        assert_eq!(style.keys.get(&shortcut(", space").unwrap()), None);
    }

    #[test]
    fn reports_mistakes_and_keeps_the_rest() {
        let (style, problems) = Style::parse(
            "colors {\n accent = red\n text = #ffffff\n}\nshape {\n gap = 9000\n size\n\
             exec = calc\n",
        );
        assert_eq!(style.text, Rgba(255, 255, 255, 255));
        assert_eq!(style.gap, 0.0);
        let lines: Vec<_> = problems.iter().map(|p| &p[..7]).collect();
        assert_eq!(
            lines,
            ["Line 2:", "Line 6:", "Line 7:", "Line 8:", "Line 5:"]
        );
    }

    #[test]
    fn a_wallpaper_cannot_lead_outside() {
        for name in [
            r"\\host\share\a.png",
            "../a.png",
            "c:a.png",
            "/etc/a.png",
            "http://a/b.png",
            "a.exe",
        ] {
            let (style, problems) = Style::parse(&format!("wallpaper {{\nimage = {name}\n}}"));
            assert_eq!((style.wallpaper, problems.len()), (Wallpaper::None, 1));
        }
        let (style, _) = Style::parse("wallpaper {\nimage = My sky.JPG\n}");
        assert_eq!(style.wallpaper, Wallpaper::File("My sky.JPG".into()));
    }

    #[test]
    fn variables_cannot_grow_without_end() {
        let mut text = "$a = 0123456789\n".to_owned();
        for _ in 0..200 {
            text.push_str("$a = $a$a$a$a\n");
        }
        Style::parse(&text);
    }

    #[test]
    fn one_setting_changes_and_the_rest_stays() {
        let set = |text| with_setting(text, "window", "blur", "mica");
        assert_eq!(
            set("# Mine\nwindow {\n    blur = none\n    corners = small\n}\n"),
            "# Mine\nwindow {\n    blur = mica\n    corners = small\n}\n"
        );
        // The blur of a wallpaper is another one.
        let other = "wallpaper {\n    blur = 30\n}\n";
        assert_eq!(
            set(other),
            format!("{other}\nwindow {{\n    blur = mica\n}}\n")
        );
        for text in ["", "window {\n}\n", "blur = 1", other] {
            assert_eq!(Style::parse(&set(text)).0.blur, Blur::Mica);
        }
    }

    #[test]
    fn opacity_suits_the_blur_unless_given() {
        let opacity = |text| Style::parse(text).0.window_opacity();
        assert_eq!(opacity(""), 1.0);
        assert_eq!(opacity("window {\n opacity = 0.5\n}"), 0.5);
        assert_eq!(opacity("window {\n blur = mica\n opacity = 0.9\n}"), 0.9);
        if cfg!(windows) {
            assert!(opacity("window {\n blur = mica\n}") < 1.0);
        }
        let clear = "colors {\n background = #00000080\n}\nwindow {\n blur = mica\n}";
        assert_eq!(opacity(clear), 1.0);
    }

    #[test]
    fn the_mini_player_has_settings_of_its_own() {
        let (style, problems) = Style::parse(
            "mini {\n lyrics = below\n lyrics-lines = 3\n background = #111 #222 90deg\n\
             on-top = no\n height = 20\n speed = 1\n}\n",
        );
        assert_eq!(style.mini.lyrics, MiniLyrics::Below);
        assert_eq!((style.mini.lyrics_lines, style.mini.on_top), (3, false));
        assert!(matches!(style.mini.background, MiniBackground::Fill(f) if f.colors.len() == 2));
        assert_eq!(style.mini.height, 84.0);
        assert_eq!(problems.len(), 2);
    }

    /// The usual look is where people find out what there is.
    #[test]
    fn the_usual_look_lists_the_defaults() {
        let (style, problems) = Style::parse(include_str!("../looks/Gold.conf"));
        assert_eq!(problems, [""; 0]);
        assert_eq!(style, Style::default());
    }

    #[test]
    fn keys_move_to_another_look() {
        let mine = "shape {\n}\nbind = , Q, close # quick\n";
        let moved = keep_keys(mine, "colors {\n}\n");
        assert_eq!(moved, "colors {\n}\n\nbind = , Q, close # quick\n");
        let own = "bind = , W, close";
        assert_eq!(keep_keys(mine, own), own);
    }
}
