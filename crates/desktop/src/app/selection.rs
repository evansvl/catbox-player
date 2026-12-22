//! Chosen rows, and what can be done with several tracks at once.

use std::collections::HashSet;

use slint::Model;

use super::*;
use crate::queue::reordered;

impl App {
    pub(super) fn select(&self, row: usize, ctrl: bool, shift: bool) {
        let rows = self.tracks.borrow().clone();
        if self.file_at(row).is_none() {
            return;
        }
        let anchor = self.anchor.get().min(rows.row_count() - 1);
        let range = anchor.min(row)..=anchor.max(row);
        self.mark(|i, marked| match (ctrl, shift) {
            (_, true) => range.contains(&i) || (ctrl && marked),
            (true, false) => marked != (i == row),
            (false, false) => i == row,
        });
        if !shift {
            self.anchor.set(row);
        }
        self.ui.set_selected(row as i32);
    }

    /// Decides anew for each row whether it is chosen.
    pub(super) fn mark(&self, choose: impl Fn(usize, bool) -> bool) {
        let rows = self.tracks.borrow().clone();
        let mut count = 0;
        for (i, mut row) in rows.iter().enumerate() {
            let marked = self.file_at(i).is_some() && choose(i, row.marked);
            count += i32::from(marked);
            if row.marked != marked {
                row.marked = marked;
                rows.set_row_data(i, row);
            }
        }
        self.ui.set_marked_count(count);
    }

    fn file_at(&self, row: usize) -> Option<FileName> {
        self.rows.borrow().get(row).cloned().flatten()
    }

    fn chosen_rows(&self) -> Vec<usize> {
        let rows = self.tracks.borrow().clone();
        let marked = rows.iter().enumerate().filter(|(_, row)| row.marked);
        marked.map(|(i, _)| i).collect()
    }

    pub(super) fn chosen(&self) -> Vec<FileName> {
        let rows = self.chosen_rows();
        rows.into_iter().filter_map(|i| self.file_at(i)).collect()
    }

    fn chosen_positions(&self) -> Vec<usize> {
        let positions = self.positions.borrow();
        let rows = self.chosen_rows().into_iter();
        rows.filter_map(|i| positions.get(i).copied()).collect()
    }

    pub(super) fn enqueue_chosen(&self, next: bool) {
        let mut files = self.chosen();
        if files.is_empty() {
            return;
        }
        let count = files.len();
        self.control(|p, find| {
            if next {
                // Each goes right after the current one, so the last comes first.
                files.reverse();
            }
            for file in files {
                if next {
                    p.queue.play_next(file);
                } else {
                    p.queue.append(file);
                }
            }
            p.refresh_next(find);
        });
        let what = match count {
            1 => "Added to the queue".to_owned(),
            n => format!("{n} tracks added to the queue"),
        };
        self.ui.set_notice(what.into());
    }

    /// Takes the hearts away only if all have one.
    pub(super) fn like_chosen(self: &Rc<Self>) {
        let files = self.chosen();
        self.edit(|library| {
            let liked = library.liked()?;
            let all = files.iter().all(|f| liked.contains(f));
            for file in &files {
                library.set_liked(file, !all)?;
            }
            Ok(())
        });
    }

    pub(super) fn add_chosen_to(self: &Rc<Self>, id: &str) {
        let files = self.chosen();
        self.edit(|library| {
            if let Some(mut playlist) = playlist(library, id)? {
                for file in files {
                    if !playlist.tracks.contains(&file) {
                        playlist.tracks.push(file);
                    }
                }
                library.save_playlist(&playlist)?;
            }
            Ok(())
        });
    }

    /// Out of the queue or the playlist on screen.
    pub(super) fn take_out_chosen(self: &Rc<Self>) {
        if self.ui.get_view() == View::Queue {
            let positions = self.chosen_positions();
            self.control(|p, find| {
                for position in positions.into_iter().rev() {
                    p.queue.remove(position);
                }
                p.refresh_next(find);
            });
            return;
        }
        let files = self.chosen();
        let id = self.ui.get_playlist_id();
        self.edit(|library| {
            if let Some(mut playlist) = playlist(library, &id)? {
                playlist.tracks.retain(|f| !files.contains(f));
                library.save_playlist(&playlist)?;
            }
            Ok(())
        });
    }

    pub(super) fn remove_chosen(self: &Rc<Self>) {
        let files = self.chosen();
        self.edit(|library| files.iter().try_for_each(|f| library.remove_track(f)));
        let current = self.playback.borrow().track().cloned();
        self.control(|p, find| {
            if current.is_some_and(|c| files.contains(&c)) {
                if p.is_playing() {
                    p.next(find);
                } else {
                    p.stop();
                }
            }
            p.refresh_next(find);
        });
    }

    /// Puts the chosen rows before another one.
    pub(super) fn move_chosen(self: &Rc<Self>, before: usize) {
        if self.ui.get_view() == View::Queue {
            let chosen = self.chosen_positions();
            let (target, end) = {
                let positions = self.positions.borrow();
                let end = positions.last().map_or(0, |p| p + 1);
                (positions.get(before).copied(), end)
            };
            self.control(|p, find| {
                p.queue.rearrange(&chosen, target.unwrap_or(end));
                p.refresh_next(find);
            });
            return;
        }
        let (files, target) = (self.chosen(), self.file_at(before));
        let id = self.ui.get_playlist_id();
        self.edit(|library| {
            if let Some(mut playlist) = playlist(library, &id)? {
                playlist.tracks = reordered(&playlist.tracks, &files, target.as_ref());
                library.save_playlist(&playlist)?;
            }
            Ok(())
        });
    }

    pub(super) fn copy_links(&self) {
        let files = self.chosen();
        let links: Vec<_> = files
            .iter()
            // The address is public: whoever has it can listen.
            .map(|file| format!("{}/{file}", self.endpoints.files))
            .collect();
        self.ui.invoke_copy(links.join("\n").into());
        let copied = if links.len() == 1 {
            "Link copied"
        } else {
            "Links copied"
        };
        self.ui.set_notice(copied.into());
    }

    /// Shows rows in place of those on screen. Chosen tracks stay so.
    pub(super) fn show_rows(&self, mut rows: Vec<TrackRow>, files: Vec<Option<FileName>>) {
        // In the queue a track may be there twice, so only the place tells.
        let is_queue = self.ui.get_view() == View::Queue;
        let chosen: HashSet<FileName> = if is_queue && *self.rows.borrow() != files {
            HashSet::new()
        } else {
            self.chosen().into_iter().collect()
        };
        let before: HashSet<usize> = self.chosen_rows().into_iter().collect();
        for (i, (row, file)) in rows.iter_mut().zip(&files).enumerate() {
            row.marked = file.as_ref().is_some_and(|f| chosen.contains(f))
                && (!is_queue || before.contains(&i));
        }
        self.ui
            .set_marked_count(rows.iter().filter(|r| r.marked).count() as i32);
        let model = Rc::new(VecModel::from(rows));
        *self.rows.borrow_mut() = files;
        *self.tracks.borrow_mut() = model.clone();
        self.ui.set_tracks(model.into());
    }
}
