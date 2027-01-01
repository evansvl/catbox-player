//! Looks as the phone uses them. They are the same as on the computer; what only
//! a window has does nothing here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use catbox_look::style::{self, Accent, Fill, Rgba, Style, Wallpaper};
use catbox_look::{Looks, Removed};

use crate::{Failure, Result, path_text};

#[derive(Clone, Debug, uniffi::Record)]
pub struct NamedLook {
    pub name: String,
    pub text: String,
    /// Whether it was added here, rather than having come with the player.
    pub own: bool,
}

/// What the text of a look means. Colors are written as 0xAARRGGBB.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LookView {
    /// One, or several for a gradient.
    pub background: Vec<u32>,
    /// Where the gradient goes, clockwise from upwards.
    pub degrees: f32,
    pub bar: u32,
    pub raised: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub error: u32,
    pub accent: u32,
    /// The color of the cover comes before `accent`.
    pub accent_of_cover: bool,
    /// Dark on light.
    pub light: bool,
    /// Path of a picture behind everything.
    pub picture: Option<String>,
    /// The cover of what plays is that picture.
    pub cover_behind: bool,
    /// From 0 to 100.
    pub blur: f32,
    pub picture_opacity: f32,
    /// Factors for the usual sizes.
    pub corners: f32,
    pub text_size: f32,
    pub lyrics_size: f32,
    /// Lines that make no sense, for the one who writes the look.
    pub problems: Vec<String>,
}

/// The look in use and those to choose from.
#[derive(uniffi::Object)]
pub struct LookBook {
    looks: Looks,
}

#[uniffi::export]
impl LookBook {
    #[uniffi::constructor]
    pub fn open(dir: &str) -> Arc<Self> {
        Arc::new(Self {
            looks: Looks::new(Path::new(dir)),
        })
    }

    pub fn current(&self) -> String {
        self.looks.current()
    }

    pub fn save_current(&self, text: &str) -> Result<()> {
        Ok(self.looks.save_current(text)?)
    }

    pub fn list(&self) -> Vec<NamedLook> {
        let named = |look: catbox_look::Look| NamedLook {
            own: look.file.is_some(),
            name: look.name,
            text: look.text,
        };
        self.looks.list().into_iter().map(named).collect()
    }

    /// Takes a look into use. The one before is kept in the list if it is
    /// nowhere else. Returns the text, with the keys for the computer.
    pub fn choose(&self, text: &str) -> Result<String> {
        let old = self.looks.current();
        self.looks.keep(&old, !style::has_keys(text))?;
        let text = style::keep_keys(&old, text);
        self.looks.save_current(&text)?;
        Ok(text)
    }

    /// Returns the name it got.
    pub fn add(&self, name: &str, text: &str) -> Result<String> {
        check_length(text)?;
        Ok(self.looks.add(name, text)?)
    }

    /// Removes a look that was added.
    pub fn remove(&self, name: &str) -> Result<()> {
        let looks = self.looks.list();
        let own = looks.iter().find(|l| l.file.is_some() && l.name == name);
        let own = own.ok_or_else(|| Failure::Unknown("the look".into()))?;
        let _: Removed = self.looks.remove(own)?;
        Ok(())
    }

    /// Takes a picture for looks and returns its name for the setting.
    pub fn add_picture(&self, path: &str, extension: &str) -> Result<String> {
        let data = std::fs::read(path)?;
        let hash = crate::hash_bytes(&data);
        let name = format!("picture-{hash:016x}.{extension}");
        std::fs::create_dir_all(&self.looks.dir)?;
        std::fs::write(self.looks.dir.join(&name), data)?;
        Ok(name)
    }

    pub fn read(&self, text: &str) -> LookView {
        let (style, problems) = Style::parse(text);
        let usual = Style::default();
        // There is nothing behind the app that could be seen through it.
        let solid = |color| over(color, style.popup);
        let base = solid(style.background.first());
        let bar = over(style.player.first(), base);
        let (accent, accent_of_cover) = match style.accent {
            Accent::Fixed(color) => (color, false),
            Accent::Cover(color) => (color, true),
        };
        let picture: Option<PathBuf> = match &style.wallpaper {
            Wallpaper::File(name) => Some(self.looks.dir.join(name)).filter(|p| p.is_file()),
            _ => None,
        };
        let Fill { colors, degrees } = &style.background;
        LookView {
            background: colors.iter().map(|c| number(solid(*c))).collect(),
            degrees: *degrees,
            bar: number(bar),
            raised: number(over(style.raised, bar)),
            line: number(over(style.line, bar)),
            text: number(over(style.text, bar)),
            dim: number(over(style.dim, bar)),
            error: number(over(style.error, bar)),
            accent: number(over(accent, bar)),
            accent_of_cover,
            light: is_light(bar),
            picture: picture.map(path_text),
            cover_behind: style.wallpaper == Wallpaper::Cover,
            blur: style.wallpaper_blur,
            picture_opacity: style.wallpaper_opacity,
            corners: style.phone.corners,
            text_size: style.phone.text_size,
            lyrics_size: style.lyrics_size / usual.lyrics_size,
            problems,
        }
    }

    /// The text of a look with one setting changed.
    pub fn with(&self, text: &str, section: &str, name: &str, value: &str) -> String {
        style::with_setting(text, section, name, value)
    }
}

fn check_length(text: &str) -> Result<()> {
    if text.len() > style::MAX_LENGTH {
        return Err(std::io::Error::other("this file is too large for a look").into());
    }
    Ok(())
}

/// What is seen of a color in front of another, which is solid.
fn over(Rgba(r, g, b, a): Rgba, under: Rgba) -> Rgba {
    let mix = |top: u8, under: u8| {
        let (top, under, a) = (u32::from(top), u32::from(under), u32::from(a));
        ((top * a + under * (255 - a) + 127) / 255) as u8
    };
    Rgba(mix(r, under.0), mix(g, under.1), mix(b, under.2), 255)
}

fn number(Rgba(r, g, b, a): Rgba) -> u32 {
    u32::from_be_bytes([a, r, g, b])
}

/// Whether what is on it has to be dark.
fn is_light(Rgba(r, g, b, _): Rgba) -> bool {
    (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10 > 140
}
