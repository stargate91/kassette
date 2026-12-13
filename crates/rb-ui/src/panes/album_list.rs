use crate::RustbarApp;
use crate::panes::{AlbumContextAction, PendingAction};
use crate::widgets::clear_icon_button;
use eframe::egui;
use std::sync::Arc;

fn album_node_context_menu(
    action: &mut PendingAction,
    resp: &egui::Response,
    artist: &str,
    album: Option<&str>,
) {
    resp.context_menu(|ui| {
        for (kind, label) in [
            (AlbumContextAction::Play, "Play"),
            (AlbumContextAction::SendToCurrent, "Send to Current Playlist"),
            (AlbumContextAction::AddToCurrent, "Add to Current Playlist"),
            (AlbumContextAction::SendToNew, "Send to New Playlist"),
        ] {
            if ui.button(label).clicked() {
                action.album_context = Some((
                    kind,
                    artist.to_string(),
                    album.map(str::to_string),
                ));
                ui.close();
            }
        }
    });
}

pub(crate) fn show_album_list(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.label("Filter:");
        let resp = ui.add_sized(
            [ui.available_width() - 32.0, 22.0],
            egui::TextEdit::singleline(&mut app.search_query)
                .hint_text("Query (%artist% HAS ... or text)"),
        );
        if app.focus_search_requested {
            resp.request_focus();
            app.focus_search_requested = false;
        }
        if resp.changed() {
            action.rebuild_filter = true;
        }
        if clear_icon_button(ui, "Clear Filter (Esc)").clicked() {
            app.search_query.clear();
            action.album_filter = Some(None);
        }
    });
    ui.separator();

    let tree = Arc::clone(&app.cached_album_tree);
    egui::ScrollArea::vertical().show(ui, |ui| {
        let all_selected = app.album_filter.is_none();
        if ui
            .selectable_label(all_selected, format!("All Music ({})", app.tracks.len()))
            .clicked()
        {
            action.album_filter = Some(None);
        }

        for (artist, albums) in tree.iter() {
            let art_total: usize = albums.iter().map(|(_, c)| *c).sum();
            let is_art_sel = app
                .album_filter
                .as_ref()
                .is_some_and(|(a, alb)| a == artist && alb.is_none());

            let header_res = egui::CollapsingHeader::new(format!("{artist} ({art_total})"))
                .id_salt(("art", artist))
                .show(ui, |ui| {
                    let art_resp = ui.selectable_label(is_art_sel, "All by Artist");
                    if art_resp.clicked() {
                        action.album_filter = Some(Some((artist.clone(), None)));
                    }
                    album_node_context_menu(action, &art_resp, artist, None);
                    for (album, count) in albums {
                        let is_alb_sel = app.album_filter.as_ref().is_some_and(
                            |(a, alb)| a == artist && alb.as_deref() == Some(album.as_str()),
                        );
                        let alb_resp = ui.selectable_label(is_alb_sel, format!("{album} ({count})"));
                        if alb_resp.clicked() {
                            action.album_filter =
                                Some(Some((artist.clone(), Some(album.clone()))));
                        }
                        album_node_context_menu(action, &alb_resp, artist, Some(album.as_str()));
                    }
                });
            album_node_context_menu(action, &header_res.header_response, artist, None);
        }
    });
}

