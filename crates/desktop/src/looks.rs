//! Where looks are kept, and how they reach the interface.

use std::path::{Path, PathBuf};
use std::{fs, io};

use image::RgbaImage;
use slint::{Color, ComponentHandle, Rgba8Pixel, SharedPixelBuffer};

use crate::style::{self, Accent, AlbumTitles, MAX_LENGTH, Rgba, Style};
use crate::{AppWindow, Fill, LookRow, Theme};

const BUILT_IN: [(&str, &str); 7] = [
    ("Gold", include_str!("../looks/Gold.conf")),
    ("Aurora", include_str!("../looks/Aurora.conf")),
    ("Glass", include_str!("../looks/Glass.conf")),
    ("Neon", include_str!("../looks/Neon.conf")),
    ("Forest", include_str!("../looks/Forest.conf")),
    ("Mono", include_str!("../looks/Mono.conf")),
    ("Paper", include_str!("../looks/Paper.conf")),
];

pub struct Looks {
    /// The look in use.
    file: PathBuf,
    /// Looks to choose from, besides those built in.
    pub dir: PathBuf,
}

pub struct Look {
    pub name: String,
    pub text: String,
}

impl Looks {
    pub fn new(dir: &Path) -> Self {
        Self {
            file: dir.join("look.conf"),
            dir: dir.join("looks"),
        }
    }

    /// The look in use, or the usual one.
    pub fn current(&self) -> String {
        read(&self.file).unwrap_or_else(|_| BUILT_IN[0].1.replace("\r\n", "\n"))
    }

    pub fn save_current(&self, text: &str) -> io::Result<()> {
        // In one step, as the player may be closed at any moment.
        let new = self.file.with_extension("new");
        fs::write(&new, text)?;
        fs::rename(new, &self.file)
    }

    pub fn list(&self) -> Vec<Look> {
        let mut own: Vec<Look> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_stem()?.to_str()?.to_owned();
                let is_look = path.extension()?.eq_ignore_ascii_case("conf");
                let text = is_look.then(|| read(&path).ok())??;
                Some(Look { name, text })
            })
            .collect();
        own.sort_by_key(|look| look.name.to_lowercase());
        let built_in = BUILT_IN.iter().map(|(name, text)| Look {
            name: (*name).to_owned(),
            text: text.replace("\r\n", "\n"),
        });
        built_in.chain(own).collect()
    }

    /// Keeps a look that exists nowhere else before another takes its place.
    /// Changes to keys alone do not count if the keys move along.
    pub fn keep(&self, text: &str, keys_move: bool) -> io::Result<()> {
        let essence = |text: &str| {
            let mut style = Style::parse(text).0;
            if keys_move {
                style.keys.clear();
            }
            style
        };
        let same = |look: &Look| essence(&look.text) == essence(text);
        if self.list().iter().any(same) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        let names = (1..).map(|n| match n {
            1 => "My look.conf".to_owned(),
            n => format!("My look {n}.conf"),
        });
        for name in names {
            let path = self.dir.join(name);
            if !path.exists() {
                return fs::write(path, text);
            }
        }
        Ok(())
    }

    /// Adds a look from a file, without replacing one of the same name.
    pub fn import(&self, path: &Path) -> io::Result<String> {
        let text = read(path)?;
        fs::create_dir_all(&self.dir)?;
        let target = self.dir.join(path.file_name().unwrap_or_default());
        if !target.exists() {
            fs::write(target, &text)?;
        }
        Ok(text)
    }
}

fn read(path: &Path) -> io::Result<String> {
    if fs::metadata(path)?.len() > MAX_LENGTH as u64 {
        return Err(io::Error::other("this file is too large for a look"));
    }
    let text = String::from_utf8(fs::read(path)?).map_err(io::Error::other)?;
    Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// How a look presents itself in the list.
pub fn row(look: &Look) -> LookRow {
    let (style, _) = Style::parse(&look.text);
    let (Accent::Fixed(accent) | Accent::Cover(accent)) = style.accent;
    LookRow {
        name: look.name.as_str().into(),
        background: opaque(&style.background),
        text: color(style.text),
        accent: color(accent),
    }
}

/// Everything but the accent color and the wallpaper, which may need a cover.
pub fn apply(style: &Style, ui: &AppWindow) {
    let theme = ui.global::<Theme>();
    theme.set_light(style.is_light());
    theme.set_background_fill(fill(&style.background));
    theme.set_title_bar_fill(fill(&style.title_bar));
    theme.set_list_fill(fill(&style.list));
    theme.set_panel_fill(fill(&style.panel));
    theme.set_player_fill(fill(&style.player));
    theme.set_border_fill(fill(&style.border));
    theme.set_popup(color(style.popup));
    theme.set_raised(color(style.raised));
    theme.set_line(color(style.line));
    theme.set_text(color(style.text));
    theme.set_dim(color(style.dim));
    theme.set_faint(color(style.faint));
    theme.set_error(color(style.error));
    theme.set_wallpaper_opacity(style.wallpaper_opacity);
    theme.set_font(style.font.as_str().into());
    theme.set_size(style.font_size);
    theme.set_lyrics_size(style.lyrics_size);
    theme.set_gap(style.gap);
    theme.set_rounding(style.rounding);
    theme.set_border_width(style.border_width);
    theme.set_row(style.row_height);
    theme.set_row_rounding(style.row_rounding);
    theme.set_cover_rounding(style.cover_rounding);
    theme.set_player_on_top(style.player_on_top);
    theme.set_panel_on_left(style.panel_on_left);
    theme.set_panel_width(style.panel_width);
    theme.set_album_titles(match style.album_titles {
        AlbumTitles::Left => 0,
        AlbumTitles::Center => 1,
        AlbumTitles::Right | AlbumTitles::None => 2,
    });
    theme.set_fade(style.fade as i64);
    theme.set_lyrics_scroll(style.lyrics_scroll as i64);
    #[cfg(windows)]
    color_menus(!style.is_light());
    shape_window(style, ui);
}

/// Menus are drawn by Windows, light unless the program asks otherwise. There
/// is no documented way to ask, but Explorer and many others rely on this one.
/// Where it is missing, menus stay light.
#[cfg(windows)]
#[allow(unsafe_code)]
fn color_menus(dark: bool) {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::w;
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    // SAFETY: the library stays loaded, functions are looked up by number as
    // the call allows, and these numbers have had these signatures since
    // Windows 10 1903. Before that 135 took a flag, which is as harmless.
    unsafe {
        let library = LoadLibraryExW(
            w!("uxtheme.dll"),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if library.is_null() {
            return;
        }
        let set = GetProcAddress(library, SET_PREFERRED_APP_MODE as *const u8);
        let flush = GetProcAddress(library, FLUSH_MENU_THEMES as *const u8);
        if let (Some(set), Some(flush)) = (set, flush) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(if dark { FORCE_DARK } else { FORCE_LIGHT });
            flush();
        }
    }
}

/// Without a frame Windows leaves out the shadow and the round corners too.
pub fn shape_window(style: &Style, ui: &AppWindow) {
    #[cfg(windows)]
    {
        use crate::style::{Blur, Corners};
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::platform::windows::{
            BackdropType, CornerPreference, WindowExtWindows,
        };
        use slint::winit_030::winit::window::Theme;
        ui.window().with_winit_window(|window| {
            window.set_undecorated_shadow(true);
            // Menus and what shows through the window follow it.
            window.set_theme(Some(match style.is_light() {
                true => Theme::Light,
                false => Theme::Dark,
            }));
            window.set_corner_preference(match style.corners {
                Corners::Round => CornerPreference::Round,
                Corners::Small => CornerPreference::RoundSmall,
                Corners::Square => CornerPreference::DoNotRound,
            });
            window.set_system_backdrop(match style.blur {
                Blur::None => BackdropType::None,
                Blur::Acrylic => BackdropType::TransientWindow,
                Blur::Mica => BackdropType::MainWindow,
            });
        });
    }
    #[cfg(not(windows))]
    let _ = (style, ui);
}

pub fn color(Rgba(r, g, b, a): Rgba) -> Color {
    Color::from_argb_u8(a, r, g, b)
}

fn fill(from: &style::Fill) -> Fill {
    let (start, end) = (from.first(), from.colors[from.colors.len() - 1]);
    let between = |a: u8, b: u8| a.midpoint(b);
    let middle = match from.colors[..] {
        [_, middle, _] => middle,
        _ => Rgba(
            between(start.0, end.0),
            between(start.1, end.1),
            between(start.2, end.2),
            between(start.3, end.3),
        ),
    };
    Fill {
        plain: from.colors.len() == 1,
        start: color(start),
        middle: color(middle),
        end: color(end),
        direction: from.degrees,
    }
}

fn opaque(from: &style::Fill) -> Fill {
    let mut from = from.clone();
    from.colors.iter_mut().for_each(|c| c.3 = 255);
    fill(&from)
}

/// The picture as a background: small, as it is stretched and blurred anyway.
pub fn wallpaper(picture: &RgbaImage, blur: f32) -> SharedPixelBuffer<Rgba8Pixel> {
    // Without a blur the details count.
    let side = if blur > 0.0 { 400 } else { 2560 };
    let (width, height) = picture.dimensions();
    let shrink = (side as f32 / width.max(height).max(1) as f32).min(1.0);
    let size = |length: u32| ((length as f32 * shrink) as u32).max(1);
    let mut small = image::imageops::thumbnail(picture, size(width), size(height));
    if blur > 0.0 {
        small = image::imageops::fast_blur(&small, blur * 0.4);
    }
    SharedPixelBuffer::clone_from_slice(small.as_raw(), small.width(), small.height())
}

/// The color that stands out in a picture, made fit for text on a dark or a
/// light background. Pictures without color have none.
pub fn vivid_color(picture: &RgbaImage, on_light: bool) -> Option<Rgba> {
    const HUES: usize = 24;
    let small = image::imageops::thumbnail(picture, 48, 48);
    let mut hues = [[0f32; 4]; HUES];
    for pixel in small.pixels() {
        let [r, g, b, _] = pixel.0.map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let range = max - min;
        if range < 0.1 {
            continue;
        }
        let sixth = if max == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if max == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        // Strong colors count for more than large dull areas.
        let weight = range * range;
        let hue = &mut hues[(sixth / 6.0 * HUES as f32) as usize % HUES];
        for (sum, value) in hue.iter_mut().zip([r, g, b, 1.0]) {
            *sum += value * weight;
        }
    }
    let [r, g, b, weight] = hues.into_iter().max_by(|a, b| a[3].total_cmp(&b[3]))?;
    if weight < 1.0 {
        return None;
    }
    let rgb = [r / weight, g / weight, b / weight];
    // Full strength, or it would get lost among the greys of the text.
    let (max, min) = (
        rgb[0].max(rgb[1]).max(rgb[2]),
        rgb[0].min(rgb[1]).min(rgb[2]),
    );
    let rgb = rgb.map(|value| 0.1 + (value - min) / (max - min) * 0.9);
    let light = rgb[0] * 0.3 + rgb[1] * 0.59 + rgb[2] * 0.11;
    let fit = |value: f32| match on_light {
        true if light > 0.4 => value * 0.4 / light,
        // Towards white, which keeps the hue.
        false if light < 0.55 => value + (1.0 - value) * (0.55 - light) / (1.0 - light),
        _ => value,
    };
    let [r, g, b] = rgb.map(|value| (fit(value) * 255.0).round() as u8);
    Some(Rgba(r, g, b, 255))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba as Pixel;

    #[test]
    fn built_in_looks_have_no_mistakes() {
        for (name, text) in BUILT_IN {
            let (_, problems) = Style::parse(text);
            assert_eq!(problems, [""; 0], "{name}");
        }
        assert_eq!(Style::parse(BUILT_IN[0].1).0, Style::default());
    }

    #[test]
    fn a_changed_look_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        looks.keep(&looks.current(), false).unwrap();
        looks.keep("bind = , Q, close", true).unwrap();
        assert_eq!(looks.list().len(), BUILT_IN.len());
        for _ in 0..2 {
            looks.keep("shape {\ngap = 3\n}", true).unwrap();
        }
        looks.keep("bind = , Q, close", false).unwrap();
        let names: Vec<_> = looks.list().into_iter().map(|l| l.name).collect();
        assert_eq!(names[BUILT_IN.len()..], ["My look", "My look 2"]);
    }

    #[test]
    fn finds_the_color_that_stands_out() {
        let mut picture = RgbaImage::from_pixel(60, 60, Pixel([90, 90, 90, 255]));
        assert_eq!(vivid_color(&picture, false), None);
        for x in 0..20 {
            for y in 0..60 {
                picture.put_pixel(x, y, Pixel([200, 20, 30, 255]));
            }
        }
        for on_light in [false, true] {
            let Rgba(r, g, b, _) = vivid_color(&picture, on_light).unwrap();
            assert!(r > g && r > b, "{r} {g} {b}");
        }
    }
}
