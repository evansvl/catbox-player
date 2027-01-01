//! What the menus offer. They have a window of their own.

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::event::WindowEvent;
use slint::{Model, SharedString};

use super::*;
use crate::windows::{Owner, Question, on_question, owner};
use crate::{Icons, MenuKind, MenuRow, MenuRowKind};

/// A click on the button of an open menu closes the menu first, and should not
/// open it again.
const SAME_CLICK: Duration = Duration::from_millis(400);

/// What happens on a choice.
enum Act {
    Nothing,
    Do(Box<dyn Fn(&App)>),
    /// Does it, and leaves the menu open.
    Stay(Box<dyn Fn(&App)>),
    /// Shows another menu in place of this one.
    Open(MenuKind),
}

#[derive(Default)]
pub struct Open {
    kind: Option<MenuKind>,
    /// The window it belongs to, and the place in it.
    owner: Option<Owner>,
    at: (f32, f32),
    acts: Vec<Act>,
    closed: Option<Instant>,
}

struct Lines(Vec<(MenuRow, Act)>);

impl Lines {
    fn add(&mut self, icon: SharedString, title: &str, act: Act) -> &mut MenuRow {
        let row = MenuRow {
            icon,
            title: title.into(),
            opens: matches!(act, Act::Open(_)),
            ..MenuRow::default()
        };
        self.0.push((row, act));
        &mut self.0.last_mut().expect("just added").0
    }

    fn act(
        &mut self,
        icon: SharedString,
        title: &str,
        act: impl Fn(&App) + 'static,
    ) -> &mut MenuRow {
        self.add(icon, title, Act::Do(Box::new(act)))
    }

    /// Leads back to the menu this one was opened from.
    fn back(&mut self, icon: SharedString, title: &str, to: MenuKind) {
        self.add(icon, title, Act::Open(to)).opens = false;
        self.divider();
    }

    fn title(&mut self, title: &str) -> &mut MenuRow {
        let row = self.add(SharedString::new(), title, Act::Nothing);
        row.kind = MenuRowKind::Title;
        row
    }

    fn divider(&mut self) {
        self.add(SharedString::new(), "", Act::Nothing).kind = MenuRowKind::Divider;
    }
}

impl App {
    pub(super) fn connect_menu(self: &Rc<Self>) {
        let menu = &self.windows.menu;
        self.ui.on_open_menu(|kind, x, y| {
            post(move |app| app.open_menu(kind, (x, y)));
        });
        // Later, as the app may be in the middle of something.
        let ask = |question| {
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = APP.with_borrow(Clone::clone) {
                    app.ask(question);
                }
            });
        };
        on_question(&self.ui, ask);
        self.windows.on_question(ask);
        menu.on_chosen(|row| post(move |app| app.choose_in_menu(row as usize)));
        menu.on_visit(|album| post(move |app| app.visit_from_menu(album)));
        self.ui
            .on_visit_artist(|file, x, y| post(move |app| app.visit_artist(&file, (x, y))));
        self.ui
            .on_visit_album(|file| post(move |app| app.visit(&file, View::Albums, 0)));
        menu.on_step(|by| post(move |app| app.step_in_menu(by)));
        menu.on_leave(|| {
            post(|app| {
                app.close_menu();
                app.focus_owner();
            });
        });
        // A click anywhere else.
        menu.window().on_winit_window_event(|_, event| {
            if matches!(event, WindowEvent::Focused(false)) {
                post(|app| app.close_menu());
            }
            slint::winit_030::EventResult::Propagate
        });
    }

    fn open_menu(&self, kind: MenuKind, at: (f32, f32)) {
        {
            let mut open = self.menu.borrow_mut();
            let button = matches!(kind, MenuKind::Main | MenuKind::Smart | MenuKind::New);
            let just_closed = open.closed.is_some_and(|t| t.elapsed() < SAME_CLICK);
            if button && just_closed && open.kind == Some(kind) {
                open.closed = None;
                return;
            }
            open.at = at;
            open.owner = Some(owner(&self.ui));
        }
        self.fill_menu(kind);
    }

    /// Choices for a part of any window.
    fn ask(&self, question: Question) {
        {
            let mut open = self.menu.borrow_mut();
            let just_closed = open.closed.is_some_and(|t| t.elapsed() < SAME_CLICK);
            let button = question.checked >= 0;
            if button && just_closed && open.kind.is_none() && open.at == question.at {
                open.closed = None;
                return;
            }
            open.at = question.at;
            open.owner = Some(question.owner);
        }
        let mut lines = Lines(Vec::new());
        for (i, title) in (0..).zip(&question.titles) {
            let answer = question.answer.clone();
            lines
                .act(SharedString::new(), title, move |_| answer(i))
                .checked = i == question.checked;
        }
        self.show_menu(None, lines);
    }

    /// Goes to the artist of a track, or asks which of them.
    fn visit_artist(&self, file: &str, at: (f32, f32)) {
        let artists = self.groups_of(file, View::Artists);
        if artists.len() < 2 {
            return self.visit(file, View::Artists, 0);
        }
        let file = file.to_owned();
        self.ask(Question {
            owner: owner(&self.ui),
            titles: artists.iter().map(|a| a.title().into()).collect(),
            checked: -1,
            at,
            answer: Rc::new(move |choice| {
                let file = file.clone();
                post(move |app| app.visit(&file, View::Artists, choice as usize));
            }),
        });
    }

    /// The same from the menu of the track, which then shows the artists.
    fn visit_from_menu(&self, album: bool) {
        let file = self.ui.get_menu_track().file;
        let kind = if album { View::Albums } else { View::Artists };
        let groups = self.groups_of(&file, kind);
        if groups.len() < 2 {
            self.close_menu();
            self.focus_owner();
            return self.visit(&file, kind, 0);
        }
        let mut lines = Lines(Vec::new());
        lines.back(self.icons().get_back(), "Artists", MenuKind::Track);
        for (i, group) in groups.iter().enumerate() {
            let file = file.clone();
            lines.act(SharedString::new(), group.title(), move |app| {
                app.visit(&file, kind, i)
            });
        }
        self.show_menu(None, lines);
    }

    fn fill_menu(&self, kind: MenuKind) {
        self.show_menu(Some(kind), self.lines(kind));
    }

    fn show_menu(&self, kind: Option<MenuKind>, lines: Lines) {
        let (rows, acts): (Vec<_>, Vec<_>) = lines.0.into_iter().unzip();
        let menu = &self.windows.menu;
        menu.set_selected(-1);
        menu.set_rows(ModelRc::new(VecModel::from(rows.clone())));
        let mut open = self.menu.borrow_mut();
        open.kind = kind;
        open.acts = acts;
        let (at, owner) = (open.at, open.owner.clone());
        drop(open);
        if let Some(owner) = owner {
            owner(&|window| self.windows.open_menu(&rows, at, window));
        }
    }

    fn close_menu(&self) {
        if self.windows.menu.window().is_visible() {
            // Fails only without a native window, which is as good as hidden.
            let _ = self.windows.menu.hide();
            self.menu.borrow_mut().closed = Some(Instant::now());
        }
    }

    fn focus_owner(&self) {
        let owner = self.menu.borrow().owner.clone();
        if let Some(owner) = owner {
            owner(&|window| {
                window.with_winit_window(|window| window.focus_window());
            });
        }
    }

    fn choose_in_menu(&self, row: usize) {
        let enabled = |row: MenuRow| row.kind == MenuRowKind::Choice && !row.disabled;
        if !self
            .windows
            .menu
            .get_rows()
            .row_data(row)
            .is_some_and(enabled)
        {
            return;
        }
        let mut open = self.menu.borrow_mut();
        let act = std::mem::replace(&mut open.acts[row], Act::Nothing);
        let kind = open.kind;
        drop(open);
        match act {
            Act::Nothing => {}
            Act::Do(act) => {
                self.close_menu();
                // What opens a window of its own takes the focus afterwards.
                self.focus_owner();
                act(self);
            }
            Act::Stay(act) => {
                act(self);
                if let Some(kind) = kind {
                    self.fill_menu(kind);
                }
            }
            Act::Open(kind) => self.fill_menu(kind),
        }
    }

    fn step_in_menu(&self, by: i32) {
        let menu = &self.windows.menu;
        let rows = menu.get_rows();
        let count = rows.row_count() as i32;
        let mut at = menu.get_selected();
        if at < 0 && by < 0 {
            at = count;
        }
        for _ in 0..count {
            at = (at + by).rem_euclid(count);
            let row = rows.row_data(at as usize).unwrap_or_default();
            if row.kind == MenuRowKind::Choice && !row.disabled {
                menu.set_selected(at);
                return;
            }
        }
    }

    fn lines(&self, kind: MenuKind) -> Lines {
        let mut lines = Lines(Vec::new());
        match kind {
            MenuKind::Main => self.main_menu(&mut lines),
            MenuKind::Sort => self.sort_menu(&mut lines),
            MenuKind::Sleep => self.sleep_menu(&mut lines),
            MenuKind::Smart => self.smart_menu(&mut lines),
            MenuKind::New => self.new_menu(&mut lines),
            MenuKind::Tab => self.tab_menu(&mut lines),
            MenuKind::Track => self.track_menu(&mut lines),
            MenuKind::Playlists => self.playlists_menu(&mut lines),
            MenuKind::Playlist => self.playlist_menu(&mut lines),
        }
        lines
    }

    fn icons(&self) -> Icons<'_> {
        self.windows.menu.global::<Icons>()
    }

    fn main_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        lines.act(icons.get_plus(), "Add files…", |app| {
            app.ui.invoke_add_files()
        });
        lines.act(icons.get_folder(), "Add folder…", |app| {
            app.ui.invoke_add_folder()
        });
        lines.act(icons.get_link(), "Import from a site…", |app| {
            app.ui.invoke_import_music()
        });
        lines
            .act(icons.get_sync(), "Sync now", |app| app.ui.invoke_sync())
            .disabled = self.ui.get_busy();
        lines.divider();
        lines.add(icons.get_sort(), "Sort by", Act::Open(MenuKind::Sort));
        let sleep = match self.ui.get_sleep() {
            0 => "Sleep timer: end of track".into(),
            minutes if minutes > 0 => format!("Sleep timer: {minutes} min"),
            _ => "Sleep timer".into(),
        };
        lines.add(icons.get_clock(), &sleep, Act::Open(MenuKind::Sleep));
        lines.divider();
        lines.act(icons.get_screen(), "Full screen", |app| {
            app.ui.invoke_toggle_full_screen()
        });
        lines.act(icons.get_shrink(), "Mini player", |app| {
            app.ui.invoke_open_mini()
        });
        lines.act(icons.get_chart(), "Statistics", |app| {
            app.ui.invoke_open_stats()
        });
        lines.act(icons.get_volume(), "Sound", |app| {
            app.ui.invoke_open_sound()
        });
        lines.act(icons.get_drop(), "Customize", |app| {
            app.ui.invoke_customize()
        });
        lines.act(icons.get_gear(), "Settings", |app| {
            app.ui.invoke_open_settings()
        });
        lines.act(icons.get_phone(), "Connect a device", |app| {
            app.ui.invoke_show_pairing()
        });
        lines.act(icons.get_info(), "About", |app| app.ui.invoke_open_about());
        let update = self.ui.get_update();
        if !update.is_empty() {
            let title = format!("Update to {update}");
            lines.act(icons.get_sync(), &title, |app| {
                app.ui.invoke_install_update()
            });
        }
        lines.divider();
        lines.act(icons.get_power(), "Quit", |app| app.ui.invoke_quit());
    }

    fn sort_menu(&self, lines: &mut Lines) {
        lines.back(self.icons().get_back(), "Sort by", MenuKind::Main);
        let (sort, descending) = (self.ui.get_sort(), self.ui.get_sort_descending());
        let columns = ["Artist and album", "Title", "Artist", "Album", "Duration"];
        for (i, name) in (0..).zip(columns) {
            // Choosing a column again turns the order around.
            let arrow = match descending {
                _ if i == 0 || i != sort => "",
                true => "  ↓",
                false => "  ↑",
            };
            let act = Act::Stay(Box::new(move |app: &App| app.ui.invoke_sort_by(i)));
            lines
                .add(SharedString::new(), &format!("{name}{arrow}"), act)
                .checked = i == sort;
        }
    }

    fn sleep_menu(&self, lines: &mut Lines) {
        lines.back(self.icons().get_back(), "Sleep timer", MenuKind::Main);
        let sleep = self.ui.get_sleep();
        let set = |minutes: i32| move |app: &App| app.ui.invoke_set_sleep(minutes);
        let icon = SharedString::new;
        lines.act(icon(), "Off", set(-1)).checked = sleep < 0;
        for minutes in [15, 30, 45, 60, 90] {
            lines.act(icon(), &format!("In {minutes} minutes"), set(minutes));
        }
        lines.act(icon(), "At the end of the track", set(0)).checked = sleep == 0;
    }

    fn smart_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        let views = [
            (icons.get_plus(), "Recently added", View::Recent),
            (icons.get_clock(), "Not played lately", View::Forgotten),
            (icons.get_star(), "Most played", View::Favorite),
        ];
        for (icon, title, view) in views {
            lines
                .act(icon, title, move |app| {
                    app.ui.invoke_show(view, SharedString::new())
                })
                .checked = self.ui.get_view() == view;
        }
    }

    fn new_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        lines.act(icons.get_plus(), "New playlist…", |app| {
            app.for_new_playlist.take();
            app.ui.set_page(Page::NewPlaylist)
        });
        lines.divider();
        let hidden = self.ui.get_hidden_tabs();
        if hidden.row_count() == 0 {
            let how = "Right-click a tab to hide it. Drag to move.";
            lines.title("No hidden tabs").details = how.into();
            return;
        }
        lines.title("Hidden tabs");
        for tab in hidden.iter() {
            lines.act(icons.get_eye(), &tab.name, move |app| {
                app.ui.invoke_restore_tab(tab.id.clone())
            });
        }
        if hidden.row_count() > 1 {
            lines.divider();
            lines.act(icons.get_eye(), "Show all", |app| {
                app.ui.invoke_restore_tab(SharedString::new())
            });
        }
    }

    fn hide_line(&self, lines: &mut Lines) {
        lines
            .act(self.icons().get_eye_off(), "Hide tab", |app| {
                let id = app.ui.get_chosen_tab().id;
                let open = app.ui.invoke_is_open(id.clone());
                app.ui.invoke_hide_tab(id, open);
            })
            .disabled = self.ui.get_tabs().row_count() < 2;
    }

    fn tab_menu(&self, lines: &mut Lines) {
        lines.title(&self.ui.get_chosen_tab().name);
        lines.divider();
        self.hide_line(lines);
    }

    fn track_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        let (track, marked) = (self.ui.get_menu_track(), self.ui.get_marked_count());
        let (row, view) = (self.ui.get_menu_row(), self.ui.get_view());
        let several = marked > 1;
        if several {
            lines.title(&format!("{marked} tracks"));
        } else {
            let row = lines.title(&track.title);
            row.artist = track.artist.clone();
            row.album = track.album.clone();
        }
        lines.divider();
        lines.act(icons.get_play(), "Play", move |app| app.ui.invoke_play(row));
        lines.act(icons.get_play_next(), "Play next", |app| {
            app.ui.invoke_play_next()
        });
        lines.act(icons.get_enqueue(), "Add to queue", |app| {
            app.ui.invoke_add_to_queue()
        });
        if view == View::Queue && (row > 0 || several) {
            lines.act(icons.get_minus(), "Remove from queue", |app| {
                app.ui.invoke_take_out()
            });
        }
        lines.divider();
        let like = match track.liked {
            true => "Remove from Liked",
            false => "Add to Liked",
        };
        lines.act(icons.get_heart(), like, |app| app.ui.invoke_like_chosen());
        let playlists = Act::Open(MenuKind::Playlists);
        lines.add(icons.get_plus(), "Add to playlist", playlists);
        if view == View::Playlist {
            lines.act(icons.get_minus(), "Remove from playlist", |app| {
                app.ui.invoke_take_out()
            });
        }
        let copy = if several { "Copy links" } else { "Copy link" };
        lines.act(icons.get_link(), copy, |app| app.ui.invoke_copy_links());
        lines.divider();
        if !several {
            let file = track.file.clone();
            lines.act(icons.get_lyrics(), "Find lyrics", move |app| {
                app.ui.invoke_find_lyrics(file.clone())
            });
            lines.act(icons.get_edit(), "Edit details…", move |app| {
                app.ui.set_edited(track.clone());
                app.ui.set_page(Page::EditTrack);
            });
        }
        lines
            .act(icons.get_trash(), "Remove from library…", |app| {
                app.ui.set_page(Page::RemoveTrack)
            })
            .danger = true;
    }

    fn playlists_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        lines.back(icons.get_back(), "Add to playlist", MenuKind::Track);
        lines.act(icons.get_plus(), "New playlist…", |app| {
            app.for_new_playlist.replace(app.chosen());
            app.ui.set_page(Page::NewPlaylist)
        });
        for playlist in self.ui.get_playlists().iter() {
            lines.act(icons.get_note(), &playlist.name, move |app| {
                app.ui.invoke_add_to_playlist(playlist.id.clone())
            });
        }
    }

    fn playlist_menu(&self, lines: &mut Lines) {
        let icons = self.icons();
        let playlist = self.ui.get_chosen();
        lines.title(&playlist.name);
        lines.divider();
        let share = if playlist.shared {
            "Shared…"
        } else {
            "Share…"
        };
        lines.act(icons.get_link(), share, |app| {
            app.ui.set_page(Page::SharePlaylist)
        });
        lines.act(icons.get_edit(), "Rename…", |app| {
            app.ui.set_page(Page::RenamePlaylist)
        });
        self.hide_line(lines);
        lines
            .act(icons.get_trash(), "Delete playlist…", |app| {
                app.ui.set_page(Page::RemovePlaylist)
            })
            .danger = true;
    }
}
