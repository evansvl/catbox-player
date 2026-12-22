//! The small windows beside the player's own.

use std::cell::Cell;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::monitor::MonitorHandle;
use slint::{Color, ComponentHandle, LogicalSize, PhysicalPosition, Timer, Weak, Window};

use crate::looks::{self, Frame};
use crate::style::Style;
use crate::{
    AboutWindow, LooksWindow, LyricsWindow, MiniWindow, PairWindow, SettingsWindow, SoundWindow,
    StatsWindow, Theme,
};

/// Between the player and a window beside it.
const GAP: f32 = 8.0;
/// Kept free at the bottom of the screen.
const TASKBAR: f32 = 48.0;

pub struct Windows {
    pub sound: SoundWindow,
    pub looks: LooksWindow,
    pub lyrics: LyricsWindow,
    pub pair: PairWindow,
    pub about: AboutWindow,
    pub settings: SettingsWindow,
    pub stats: StatsWindow,
    pub mini: MiniWindow,
    frame: Cell<Option<Frame>>,
}

/// Does the same with every window; they are of different types.
macro_rules! each {
    ($windows:expr, |$window:ident| $body:expr) => {
        each!($windows, |$window| $body, sound looks lyrics pair about settings stats mini)
    };
    ($windows:expr, |$window:ident| $body:expr, $($name:ident)*) => {
        $({
            let $window = &$windows.$name;
            $body;
        })*
    };
}

impl Windows {
    pub fn new() -> Result<Self, slint::PlatformError> {
        let windows = Self {
            sound: SoundWindow::new()?,
            looks: LooksWindow::new()?,
            lyrics: LyricsWindow::new()?,
            pair: PairWindow::new()?,
            about: AboutWindow::new()?,
            settings: SettingsWindow::new()?,
            stats: StatsWindow::new()?,
            mini: MiniWindow::new()?,
            frame: Cell::default(),
        };
        each!(windows, |window| {
            let weak = window.as_weak();
            window.on_leave(move || hide(&weak));
        });
        Ok(windows)
    }

    pub fn apply(&self, style: &Style) {
        let frame = Frame::new(style);
        self.frame.set(Some(frame));
        each!(self, |window| {
            looks::apply(style, window);
            looks::shape_window(frame, window.window());
        });
    }

    pub fn set_accent(&self, accent: Color) {
        each!(self, |window| window.global::<Theme>().set_accent(accent));
    }

    /// The program ends with its last window, so they go with the player's.
    pub fn hide(&self) {
        each!(self, |window| hide(&window.as_weak()));
    }

    /// Opens a window beside the player's, or brings it forward.
    pub fn open<T: ComponentHandle + 'static>(
        &self,
        window: &T,
        (width, height): (f32, f32),
        player: &Window,
    ) {
        let tool = window.window();
        if tool.is_visible() {
            tool.set_minimized(false);
            focus(tool);
            return;
        }
        let scale = player.scale_factor();
        let size = ((width * scale) as i32, (height * scale) as i32);
        let mut others = Vec::new();
        each!(self, |other| {
            if other.window().is_visible() {
                others.push(Area::of(other.window()));
            }
        });
        let gap = (GAP * scale) as i32;
        let (x, y) = place(size, Area::of(player), screen_of(player), &others, gap);
        tool.set_size(LogicalSize::new(width, height));
        tool.set_position(PhysicalPosition::new(x, y));
        self.show(window);
    }

    /// Shows the mini player where it was left, or in the corner of the screen.
    pub fn open_mini(&self, place: Option<(i32, i32)>, player: &Window) {
        const SIZE: (f32, f32) = (380.0, 84.0);
        let mini = self.mini.window();
        if !mini.is_visible() {
            let scale = player.scale_factor();
            let (width, height) = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
            let seen = |place: &(i32, i32)| {
                let area = Area::new(place.0, place.1, width, height);
                screens(player).iter().any(|screen| screen.contains(&area))
            };
            let corner = || {
                let screen = screen_of(player)?;
                let gap = (2.0 * GAP * scale) as i32;
                Some((screen.right - width - gap, screen.bottom - height - gap))
            };
            mini.set_size(LogicalSize::new(SIZE.0, SIZE.1));
            if let Some((x, y)) = place.filter(seen).or_else(corner) {
                mini.set_position(PhysicalPosition::new(x, y));
            }
        }
        self.show(&self.mini);
    }

    /// Shows a window, which may have been hidden, in its frame and in front.
    pub fn show<T: ComponentHandle + 'static>(&self, window: &T) {
        if window.show().is_err() {
            return;
        }
        window.window().set_minimized(false);
        let (weak, frame) = (window.as_weak(), self.frame.get());
        // The native window appears once the loop runs.
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = weak.upgrade() {
                if let Some(frame) = frame {
                    looks::shape_window(frame, window.window());
                }
                focus(window.window());
            }
        });
    }
}

/// The screen a window is on, without the taskbar.
fn screen_of(window: &Window) -> Option<Area> {
    let monitor = window
        .with_winit_window(|window| window.current_monitor())
        .flatten()?;
    let screen = area_of(&monitor);
    let taskbar = (TASKBAR * window.scale_factor()) as i32;
    Some(Area {
        bottom: screen.bottom - taskbar,
        ..screen
    })
}

fn screens(window: &Window) -> Vec<Area> {
    window
        .with_winit_window(|window| window.available_monitors().map(|m| area_of(&m)).collect())
        .unwrap_or_default()
}

fn area_of(monitor: &MonitorHandle) -> Area {
    let (from, size) = (monitor.position(), monitor.size());
    Area::new(from.x, from.y, size.width as i32, size.height as i32)
}

/// A part of the screen, in pixels.
#[derive(Clone, Copy)]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Area {
    fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn of(window: &Window) -> Self {
        let (from, size) = (window.position(), window.size());
        Self::new(from.x, from.y, size.width as i32, size.height as i32)
    }

    fn contains(&self, other: &Self) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

/// Where a new window goes: to the right of the player, to the left, below or
/// above, whichever is the first with room on the screen. Only when there is
/// none does it cover other small windows, and at last the player.
fn place(
    (width, height): (i32, i32),
    player: Area,
    screen: Option<Area>,
    others: &[Area],
    gap: i32,
) -> (i32, i32) {
    let middle = (
        (player.left + player.right - width) / 2,
        (player.top + player.bottom - height) / 2,
    );
    let Some(screen) = screen else {
        return middle;
    };
    // Along the side of the player, a window may move to stay on the screen.
    // One that is too large keeps its title on it.
    let inside = |x: i32, y: i32| {
        (
            x.min(screen.right - width).max(screen.left),
            y.min(screen.bottom - height).max(screen.top),
        )
    };
    let (x, y) = inside(player.left, player.top);
    let sides = [
        (player.right + gap, y),
        (player.left - gap - width, y),
        (x, player.bottom + gap),
        (x, player.top - gap - height),
    ];
    let area = |(x, y): (i32, i32)| Area::new(x, y, width, height);
    let fitting = || {
        sides
            .into_iter()
            .filter(|side| screen.contains(&area(*side)))
    };
    fitting()
        .find(|side| !others.iter().any(|other| other.overlaps(&area(*side))))
        .or_else(|| {
            // Lower, so that the titles of the others can be seen and reached.
            let (x, y) = fitting().next()?;
            Some(inside(x, y + 6 * gap * others.len() as i32))
        })
        .unwrap_or_else(|| inside(middle.0, middle.1))
}

fn hide<T: ComponentHandle>(window: &Weak<T>) {
    if let Some(window) = window.upgrade() {
        // Fails only without a native window, which is as good as hidden.
        let _ = window.hide();
    }
}

fn focus(window: &Window) {
    window.with_winit_window(|window| window.focus_window());
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1000,
    };

    fn beside(player: Area, others: &[Area]) -> (i32, i32) {
        place((400, 500), player, Some(SCREEN), others, 10)
    }

    #[test]
    fn a_window_goes_where_there_is_room() {
        let left = Area::new(100, 200, 1000, 600);
        assert_eq!(beside(left, &[]), (1110, 200));
        let right = Area::new(800, 200, 1000, 600);
        assert_eq!(beside(right, &[]), (390, 200));
        let wide = Area::new(0, 0, 1920, 400);
        assert_eq!(beside(wide, &[]), (0, 410));
        let low = Area::new(0, 600, 1920, 400);
        assert_eq!(beside(low, &[]), (0, 90));
        // It moves up rather than off the screen.
        let below = Area::new(100, 700, 1000, 300);
        assert_eq!(beside(below, &[]), (1110, 500));
    }

    #[test]
    fn windows_share_the_room_and_cover_the_player_last() {
        let player = Area::new(500, 200, 900, 600);
        let first = beside(player, &[]);
        assert_eq!(first, (1410, 200));
        let first = Area::new(first.0, first.1, 400, 500);
        let second = beside(player, &[first]);
        assert_eq!(second, (90, 200));
        let second = Area::new(second.0, second.1, 400, 500);
        assert_eq!(beside(player, &[first, second]), (1410, 320));
        assert_eq!(beside(SCREEN, &[]), (760, 250));
    }

    #[test]
    fn another_screen_and_a_low_one_keep_the_title_in_reach() {
        let screen = Area::new(-1920, 0, 1920, 1000);
        let player = Area::new(-1800, 100, 1000, 600);
        let at = place((400, 500), player, Some(screen), &[], 10);
        assert_eq!(at, (-790, 100));
        let low = Area::new(0, 0, 800, 400);
        assert_eq!(place((400, 500), low, Some(low), &[], 10), (200, 0));
    }
}
