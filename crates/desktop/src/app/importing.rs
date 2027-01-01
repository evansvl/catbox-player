//! The window that brings in music from other sites.

use std::sync::atomic::AtomicBool;

use slint::Model;

use super::*;
use crate::ImportRow;
use crate::fetch::{self, Item, Site};
use crate::worker::Import;

#[derive(Default)]
pub(super) struct Importing {
    name: Option<String>,
    items: Vec<Item>,
    rows: Rc<VecModel<ImportRow>>,
    /// Counts searches, so that a late answer to an old one is left out.
    search: u64,
    /// Set to end the search that is going on.
    stop_search: Arc<AtomicBool>,
    /// Set to end the import that is going on.
    stop: Option<Arc<AtomicBool>>,
}

impl App {
    pub(super) fn connect_import(self: &Rc<Self>) {
        let window = &self.windows.import;
        window.set_found(self.importing.borrow().rows.clone().into());
        let weak = Rc::downgrade(self);
        let with = move |act: fn(&Rc<App>)| {
            let weak = weak.clone();
            move || {
                if let Some(app) = weak.upgrade() {
                    act(&app);
                }
            }
        };
        window.on_find(with(|app| app.find_music()));
        window.on_start(with(|app| app.start_import()));
        window.on_stop(with(|app| app.stop_import()));
        window.on_get_program(with(|app| app.get_program()));
        window.on_toggle_all(with(|app| {
            let rows = app.importing.borrow().rows.clone();
            let all = rows.iter().all(|row| row.chosen);
            for (i, mut row) in rows.iter().enumerate() {
                row.chosen = !all;
                rows.set_row_data(i, row);
            }
            app.count_chosen();
        }));
        let weak = Rc::downgrade(self);
        window.on_through_chosen(move |way| {
            if let Some(app) = weak.upgrade() {
                app.remember("proxy_way", &way);
                app.stop_search();
            }
        });
        let weak = Rc::downgrade(self);
        window.on_proxy_edited(move |text| {
            if let Some(app) = weak.upgrade() {
                app.remember("proxy", &text.as_str());
            }
        });
        let weak = Rc::downgrade(self);
        window.on_toggle(move |i| {
            let Some(app) = weak.upgrade() else { return };
            let rows = app.importing.borrow().rows.clone();
            if let Some(mut row) = rows.row_data(i as usize) {
                row.chosen = !row.chosen;
                rows.set_row_data(i as usize, row);
            }
            app.count_chosen();
        });
    }

    pub(super) fn open_import(&self) {
        let window = &self.windows.import;
        window.set_has_program(fetch::program(&self.tools).is_some());
        self.open(window, (560.0, 520.0));
    }

    /// Downloads yt-dlp, or a newer one.
    fn get_program(&self) {
        let window = &self.windows.import;
        window.set_busy(true);
        self.import_status("Downloading yt-dlp…", false);
        let tools = self.tools.clone();
        std::thread::spawn(move || {
            let result = fetch::install(&tools);
            post(move |app| {
                let window = &app.windows.import;
                window.set_busy(false);
                window.set_has_program(fetch::program(&app.tools).is_some());
                match result {
                    Ok(()) => app.import_status("yt-dlp is up to date", false),
                    Err(error) => app.import_status(&format!("No yt-dlp: {error}"), true),
                }
            });
        });
    }

    /// What to run, or nothing if it cannot be.
    fn tool(&self) -> Option<fetch::Tool> {
        let window = &self.windows.import;
        let Some(program) = fetch::program(&self.tools) else {
            window.set_has_program(false);
            return None;
        };
        let through = match window.get_through() {
            0 => Ok(fetch::Through::Nothing),
            1 => Ok(fetch::Through::Free),
            _ => fetch::proxy(&window.get_proxy())
                .map(|proxy| proxy.map_or(fetch::Through::Nothing, fetch::Through::Own)),
        };
        match through {
            Ok(through) => Some(fetch::Tool { program, through }),
            Err(error) => {
                self.import_status(&error.to_string(), true);
                None
            }
        }
    }

    /// Lets the next one start at once, as this one may take minutes.
    fn stop_search(&self) {
        let mut importing = self.importing.borrow_mut();
        // Without a search, something else may be busy.
        if Arc::strong_count(&importing.stop_search) > 1 {
            importing.stop_search.store(true, Ordering::Relaxed);
            importing.search += 1;
            drop(importing);
            self.windows.import.set_busy(false);
            self.import_status("", false);
        }
    }

    fn find_music(&self) {
        let window = &self.windows.import;
        let query = window.get_query().trim().to_owned();
        if query.is_empty() || window.get_busy() {
            return;
        }
        let Some(tool) = self.tool() else { return };
        let site = match window.get_soundcloud() {
            true => Site::SoundCloud,
            false => Site::YouTube,
        };
        self.show_music(fetch::Found::default());
        let looking = match tool.through {
            fetch::Through::Free => "Looking through a free proxy. Finding one can take a minute…",
            _ => "Looking…",
        };
        self.import_status(looking, false);
        window.set_busy(true);
        let stop = Arc::new(AtomicBool::new(false));
        let search = {
            let mut importing = self.importing.borrow_mut();
            importing.search += 1;
            importing.stop_search = stop.clone();
            importing.search
        };
        std::thread::spawn(move || {
            let result = fetch::find(&tool, &query, site, &stop);
            post(move |app| {
                if app.importing.borrow().search != search {
                    return;
                }
                app.windows.import.set_busy(false);
                match result {
                    Ok(found) => {
                        let nothing = found.items.is_empty();
                        app.show_music(found);
                        app.import_status(if nothing { "Nothing found" } else { "" }, false);
                    }
                    Err(error) => app.import_status(&error.to_string(), true),
                }
            });
        });
    }

    fn show_music(&self, found: fetch::Found) {
        let window = &self.windows.import;
        // A link says what is wanted; a search gives much that is not.
        let chosen = found.name.is_some() || found.items.len() == 1;
        let rows: Vec<_> = found
            .items
            .iter()
            .map(|item| ImportRow {
                title: item.title.as_str().into(),
                details: item.artist.as_str().into(),
                duration: item.seconds.map(clock).unwrap_or_default().into(),
                chosen,
            })
            .collect();
        window.set_list_name(found.name.as_deref().unwrap_or_default().into());
        window.set_as_playlist(found.name.is_some());
        {
            let mut importing = self.importing.borrow_mut();
            importing.name = found.name;
            importing.items = found.items;
            importing.rows.set_vec(rows);
        }
        self.count_chosen();
    }

    fn count_chosen(&self) {
        let rows = self.importing.borrow().rows.clone();
        let count = rows.iter().filter(|row| row.chosen).count();
        self.windows.import.set_chosen(count as i32);
    }

    fn start_import(&self) {
        let window = &self.windows.import;
        if self.account.borrow().is_none() || self.importing.borrow().stop.is_some() {
            return;
        }
        let Some(tool) = self.tool() else { return };
        let mut importing = self.importing.borrow_mut();
        let chosen = importing.items.iter().zip(importing.rows.iter());
        let items: Vec<_> = chosen
            .filter(|(_, row)| row.chosen)
            .map(|(item, _)| item.clone())
            .collect();
        if items.is_empty() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let playlist = importing.name.clone().filter(|_| window.get_as_playlist());
        importing.stop = Some(stop.clone());
        drop(importing);
        window.set_importing(true);
        self.import_status("Starting…", false);
        self.send(Job::Import(Import {
            tool,
            items,
            playlist,
            stop,
        }));
    }

    /// The program that is downloading ends too.
    fn stop_import(&self) {
        if let Some(stop) = &self.importing.borrow().stop {
            stop.store(true, Ordering::Relaxed);
            self.import_status("Stopping…", false);
        }
    }

    /// Gives yt-dlp a moment to end with the player, not after it.
    pub(super) fn end_import(&self) {
        self.stop_search();
        self.stop_import();
        let started = Instant::now();
        while let Some(stop) = &self.importing.borrow().stop
            && Arc::strong_count(stop) > 1
            && started.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub(super) fn on_imported(&self) {
        self.importing.borrow_mut().stop = None;
        self.windows.import.set_importing(false);
    }

    /// What the library is doing, while that is an import.
    pub(super) fn follow_import(&self, text: &str, is_error: bool) {
        if self.windows.import.get_importing() {
            self.import_status(text, is_error);
        }
    }

    fn import_status(&self, text: &str, is_error: bool) {
        self.windows.import.set_status(text.into());
        self.windows.import.set_status_is_error(is_error);
    }
}

fn clock(seconds: f64) -> String {
    let seconds = seconds as u64;
    match seconds / 3600 {
        0 => format!("{}:{:02}", seconds / 60, seconds % 60),
        hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}
