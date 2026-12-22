//! The tabs in the title bar, which can be moved and hidden.

use super::*;
use crate::TabRow;
use crate::queue::reordered;
use slint::Model;

/// Tabs that are always there, by what they are called in the settings.
/// Playlists go by their ids, which are longer.
const FIXED: [(&str, &str, View); 7] = [
    ("all", "All music", View::All),
    ("liked", "Liked", View::Liked),
    ("queue", "Queue", View::Queue),
    ("albums", "Albums", View::Albums),
    ("artists", "Artists", View::Artists),
    ("genres", "Genres", View::Genres),
    ("smart", "For you", View::Recent),
];

/// `tabs` as the user put them. New ones come last.
fn arranged(mut tabs: Vec<TabRow>, order: &[String]) -> Vec<TabRow> {
    tabs.sort_by_key(|tab| {
        let place = order.iter().position(|id| *id == tab.id.as_str());
        place.unwrap_or(order.len())
    });
    tabs
}

impl App {
    fn tab_ids(&self, setting: &str) -> Vec<String> {
        let ids = self.library.borrow().setting(setting);
        ids.ok().flatten().unwrap_or_default()
    }

    /// All tabs in order, hidden ones too.
    fn all_tabs(&self) -> Vec<TabRow> {
        let fixed = FIXED.iter().map(|(id, name, _)| TabRow {
            id: (*id).into(),
            name: (*name).into(),
            ..TabRow::default()
        });
        let playlists = self.library.borrow().playlists().unwrap_or_default();
        let playlists = playlists.into_iter().map(|p| TabRow {
            id: p.id.into(),
            name: p.name.into(),
            count: p.tracks.len() as i32,
            shared: p.shared.is_some(),
            is_playlist: true,
        });
        arranged(fixed.chain(playlists).collect(), &self.tab_ids("tabs"))
    }

    pub(super) fn show_tabs(&self) {
        let hidden = self.tab_ids("hidden_tabs");
        let is_hidden = |tab: &TabRow| hidden.iter().any(|id| *id == tab.id.as_str());
        let (hidden, shown): (Vec<_>, Vec<_>) = self.all_tabs().into_iter().partition(is_hidden);
        // New rows would interrupt one that is being dragged.
        if !self.ui.get_tabs().iter().eq(shown.iter().cloned()) {
            self.ui.set_tabs(ModelRc::new(VecModel::from(shown)));
        }
        self.ui
            .set_hidden_tabs(ModelRc::new(VecModel::from(hidden)));
    }

    /// Goes to the first tab, without loading its tracks. `gone` is one that is
    /// about to disappear.
    pub(super) fn choose_first_tab_but(&self, gone: &str) {
        let tabs = self.ui.get_tabs();
        let Some(tab) = tabs.iter().find(|tab| tab.id != gone) else {
            return;
        };
        let fixed = FIXED.iter().find(|(id, ..)| *id == tab.id.as_str());
        self.ui
            .set_view(fixed.map_or(View::Playlist, |(.., view)| *view));
        let playlist = if tab.is_playlist {
            tab.id
        } else {
            Default::default()
        };
        self.ui.set_playlist_id(playlist);
        self.ui.set_selected(-1);
    }

    /// `selected`: it is the tab on screen.
    pub(super) fn hide_tab(&self, id: &str, selected: bool) {
        // There has to be a way back.
        if self.ui.get_tabs().row_count() < 2 {
            return;
        }
        let mut hidden = self.tab_ids("hidden_tabs");
        hidden.push(id.to_owned());
        self.remember("hidden_tabs", &hidden);
        self.show_tabs();
        if selected {
            self.choose_first_tab_but(id);
            self.reload();
        }
    }

    /// Brings a tab back to its place, or all of them for an empty `id`.
    pub(super) fn restore_tab(&self, id: &str) {
        let mut hidden = self.tab_ids("hidden_tabs");
        hidden.retain(|other| !id.is_empty() && other != id);
        self.remember("hidden_tabs", &hidden);
        self.show_tabs();
    }

    /// Puts a tab before the one at `before` on screen, or at the end.
    pub(super) fn move_tab(&self, id: &str, before: usize) {
        let order: Vec<String> = self.all_tabs().iter().map(|t| t.id.to_string()).collect();
        let before = self.ui.get_tabs().row_data(before);
        let before = before.map(|tab| tab.id.to_string());
        let order = reordered(&order, &[id.to_owned()], before.as_ref());
        self.remember("tabs", &order);
        self.show_tabs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tabs_come_last() {
        let tabs = ["all", "liked", "new"].map(|id| TabRow {
            id: id.into(),
            ..TabRow::default()
        });
        let order = ["gone", "liked", "all"].map(String::from);
        let ids: Vec<_> = arranged(tabs.into(), &order)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, ["liked", "all", "new"]);
    }
}
