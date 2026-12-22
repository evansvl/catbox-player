//! Where looks are kept, and how they reach the interface.

use std::path::{Path, PathBuf};
use std::{fs, io};

use image::RgbaImage;
use slint::{Color, ComponentHandle, Global, Rgba8Pixel, SharedPixelBuffer, Window};

use crate::style::{
    self, Accent, AlbumTitles, Align, Blur, Corners, Effect, MAX_LENGTH, Mini, MiniBackground,
    MiniButtons, MiniLyrics, Rgba, Side, Style,
};
use crate::{Fill, LineEffect, LookRow, MiniLook, MiniSide, MiniWords, Theme};

const BUILT_IN: [(&str, &str); 14] = [
    ("Gold", include_str!("../looks/Gold.conf")),
    ("Liquid Glass", include_str!("../looks/Liquid Glass.conf")),
    ("Glass", include_str!("../looks/Glass.conf")),
    ("Aurora", include_str!("../looks/Aurora.conf")),
    ("Catppuccin", include_str!("../looks/Catppuccin.conf")),
    ("Tokyo Night", include_str!("../looks/Tokyo Night.conf")),
    ("Rose Pine", include_str!("../looks/Rose Pine.conf")),
    ("Dracula", include_str!("../looks/Dracula.conf")),
    ("Nord", include_str!("../looks/Nord.conf")),
    ("Gruvbox", include_str!("../looks/Gruvbox.conf")),
    ("Forest", include_str!("../looks/Forest.conf")),
    ("Mono", include_str!("../looks/Mono.conf")),
    ("Latte", include_str!("../looks/Latte.conf")),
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
    /// None for those built in.
    pub file: Option<PathBuf>,
}

/// A look that was removed and can come back.
pub enum Removed {
    BuiltIn(String),
    /// Where it was, and where it is now.
    Own(PathBuf, PathBuf),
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
        let built_in = BUILT_IN.iter().map(|(name, text)| Look {
            name: (*name).to_owned(),
            text: text.replace("\r\n", "\n"),
            file: None,
        });
        built_in.chain(own_looks(&self.dir)).collect()
    }

    /// Removed looks stay in a folder of their own.
    fn removed(&self) -> PathBuf {
        self.dir.join("removed")
    }

    /// Takes a look out of the list. One built in has to be hidden by the caller.
    pub fn remove(&self, look: &Look) -> io::Result<Removed> {
        let Some(file) = &look.file else {
            return Ok(Removed::BuiltIn(look.name.clone()));
        };
        fs::create_dir_all(self.removed())?;
        let target = free_name(&self.removed(), &look.name);
        fs::rename(file, &target)?;
        Ok(Removed::Own(file.clone(), target))
    }

    /// Puts a look back, beside another that has taken its name meanwhile.
    pub fn put_back(&self, was: &Path, now: &Path) -> io::Result<()> {
        let name = was.file_stem().unwrap_or_default().to_string_lossy();
        let target = match was.exists() {
            true => free_name(&self.dir, &name),
            false => was.to_owned(),
        };
        fs::rename(now, target)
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
        // One that was removed while in use is not wanted back.
        let removed = own_looks(&self.removed());
        if self.list().iter().chain(&removed).any(same) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        fs::write(free_name(&self.dir, "My look"), text)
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

/// `name.conf`, or `name 2.conf` and so on if there is one.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.conf"));
    let mut number = 2;
    while path.exists() {
        path = dir.join(format!("{name} {number}.conf"));
        number += 1;
    }
    path
}

fn own_looks(dir: &Path) -> Vec<Look> {
    let mut own: Vec<Look> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_stem()?.to_str()?.to_owned();
            let is_look = path.extension()?.eq_ignore_ascii_case("conf");
            let text = is_look.then(|| read(&path).ok())??;
            Some(Look {
                name,
                text,
                file: Some(path),
            })
        })
        .collect();
    own.sort_by_key(|look| look.name.to_lowercase());
    own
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
pub fn apply<T: ComponentHandle>(style: &Style, ui: &T)
where
    for<'a> Theme<'a>: Global<'a, T>,
{
    let theme = ui.global::<Theme>();
    theme.set_light(style.is_light());
    // The areas lie on the background, so each of them has to let more through
    // for what is behind to be seen under both.
    let opacity = style.window_opacity();
    let area = opacity.powi(3);
    let background = faded(&style.background, opacity);
    theme.set_see_through(background.colors.iter().any(|c| c.3 < 255));
    theme.set_background_fill(fill(&background));
    theme.set_title_bar_fill(fill(&faded(&style.title_bar, area)));
    theme.set_list_fill(fill(&faded(&style.list, area)));
    theme.set_panel_fill(fill(&faded(&style.panel, area)));
    theme.set_player_fill(fill(&faded(&style.player, area)));
    theme.set_tool_window(color(tool_background(style)));
    theme.set_border_fill(fill(&style.border));
    theme.set_popup(color(style.popup));
    theme.set_raised(color(style.raised));
    theme.set_line(color(style.line));
    theme.set_text(color(style.text));
    theme.set_dim(color(style.dim));
    theme.set_faint(color(style.faint));
    theme.set_error(color(style.error));
    theme.set_wallpaper_opacity(style.wallpaper_opacity * area);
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
}

pub fn mini_look(mini: &Mini) -> MiniLook {
    let side = |side| match side {
        Side::Start => MiniSide::Start,
        Side::End => MiniSide::End,
        Side::None => MiniSide::None,
    };
    let none = style::Fill {
        colors: vec![Rgba(0, 0, 0, 0)],
        degrees: 0.0,
    };
    MiniLook {
        height: mini.height,
        lyrics: match mini.lyrics {
            MiniLyrics::Title => MiniWords::Title,
            MiniLyrics::Below => MiniWords::Below,
            MiniLyrics::None => MiniWords::None,
        },
        lines: mini.lyrics_lines.into(),
        size: mini.lyrics_size,
        align: match mini.lyrics_align {
            Align::Left => 0,
            Align::Center => 1,
            Align::Right => 2,
        },
        effect: match mini.lyrics_effect {
            Effect::None => LineEffect::None,
            Effect::Fade => LineEffect::Fade,
            Effect::Rise => LineEffect::Rise,
            Effect::Wipe => LineEffect::Wipe,
        },
        cover: side(mini.cover),
        buttons: mini.buttons != MiniButtons::None,
        buttons_on_hover: mini.buttons == MiniButtons::Hover,
        progress: side(mini.progress),
        plain: mini.background == MiniBackground::Auto,
        over_cover: mini.background == MiniBackground::Cover,
        background: fill(match &mini.background {
            MiniBackground::Fill(given) => given,
            _ => &none,
        }),
        on_top: mini.on_top,
    }
}

/// The menu of the tray icon is drawn by Windows, light unless the program asks
/// otherwise. There is no documented way to ask, but Explorer and many others
/// rely on this one.
/// Where it is missing, menus stay light.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn color_menus(dark: bool) {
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

/// What Windows draws around a window without a frame.
#[derive(Clone, Copy)]
pub struct Frame {
    light: bool,
    corners: Corners,
    blur: Blur,
}

impl Frame {
    pub fn new(style: &Style) -> Self {
        Self {
            light: style.is_light(),
            corners: style.corners,
            blur: style.blur,
        }
    }
}

/// Without a frame Windows leaves out the shadow and the round corners too.
pub fn shape_window(frame: Frame, window: &Window) {
    #[cfg(windows)]
    {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::platform::windows::{
            BackdropType, CornerPreference, WindowExtWindows,
        };
        use slint::winit_030::winit::window::Theme;
        window.with_winit_window(|window| {
            window.set_undecorated_shadow(true);
            // Menus and what shows through the window follow it.
            window.set_theme(Some(match frame.light {
                true => Theme::Light,
                false => Theme::Dark,
            }));
            window.set_corner_preference(match frame.corners {
                Corners::Round => CornerPreference::Round,
                Corners::Small => CornerPreference::RoundSmall,
                Corners::Square => CornerPreference::DoNotRound,
            });
            window.set_system_backdrop(match frame.blur {
                Blur::None => BackdropType::None,
                Blur::Acrylic => BackdropType::TransientWindow,
                // The stronger of the two kinds of mica.
                Blur::Mica => BackdropType::TabbedWindow,
            });
            keep_blur(window, frame.blur != Blur::None);
        });
    }
    #[cfg(not(windows))]
    let _ = (frame.light, frame.corners, frame.blur, window);
}

/// Windows blurs only what is behind the active window, and makes the others
/// plain. With several windows side by side that looks broken, so ours are drawn
/// as active ones all the time.
#[cfg(windows)]
#[allow(unsafe_code)]
fn keep_blur(window: &slint::winit_030::winit::window::Window, keep: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_NCACTIVATE};
    const ID: usize = 1;

    unsafe extern "system" fn on_message(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        // SAFETY: passes on what Windows has called this with.
        unsafe {
            // The program itself still has to learn the truth.
            let result = DefSubclassProc(window, message, w, l);
            if message == WM_NCACTIVATE && w == 0 {
                DefWindowProcW(window, WM_NCACTIVATE, 1, l);
            }
            result
        }
    }

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = handle.hwnd.get() as HWND;
    // SAFETY: the window exists and belongs to this thread, where all of the
    // interface runs. Setting the same function again changes nothing.
    unsafe {
        if keep {
            SetWindowSubclass(window, Some(on_message), ID, 0);
            DefWindowProcW(window, WM_NCACTIVATE, 1, 0);
        } else {
            RemoveWindowSubclass(window, Some(on_message), ID);
        }
    }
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

fn faded(from: &style::Fill, opacity: f32) -> style::Fill {
    let mut from = from.clone();
    for color in &mut from.colors {
        color.3 = (f32::from(color.3) * opacity) as u8;
    }
    from
}

/// The small windows have the color of menus, as see-through as the player.
fn tool_background(style: &Style) -> Rgba {
    let background = f32::from(style.background.first().3) / 255.0;
    let mut color = style.popup;
    color.3 = (background * style.window_opacity() * 255.0) as u8;
    color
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
    fn a_removed_look_comes_back_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        let text = "shape {\ngap = 3\n}";
        looks.keep(text, true).unwrap();
        let own = looks.list().pop().unwrap();
        let Removed::Own(was, now) = looks.remove(&own).unwrap() else {
            panic!("it is not built in");
        };
        // It was in use, and another is chosen.
        looks.keep(text, true).unwrap();
        assert_eq!(looks.list().len(), BUILT_IN.len());
        looks.keep("shape {\ngap = 4\n}", true).unwrap();
        looks.put_back(&was, &now).unwrap();
        let names: Vec<_> = looks.list().into_iter().map(|l| l.name).collect();
        assert_eq!(names[BUILT_IN.len()..], ["My look", "My look 2"]);
        let built_in = looks.remove(&looks.list()[0]).unwrap();
        assert!(matches!(built_in, Removed::BuiltIn(name) if name == "Gold"));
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
