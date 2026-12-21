pub mod album_grid;
pub mod album_list;
pub mod facets;
pub mod insights;
pub mod lyrics;
pub mod playlist;
pub mod properties;
pub mod queue;
pub mod radio;
pub mod visuals;
pub mod vumeter;

pub(crate) use crate::actions::{AlbumContextAction, PendingAction};
use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::WidgetText;
use egui_tiles::{Behavior, Tile, TileId, Tiles, Tree, UiResponse};
use facets::show_facets_pane;
use insights::show_insights_pane;
use lyrics::show_lyrics_pane;
use queue::show_queue_pane;
use radio::show_radio_browser_pane;
use rb_core::{Playlist, TrackId};
use serde::{Deserialize, Serialize};
use vumeter::show_vumeter_pane;

/// Shared context-menu section for playing, queueing, and sending library tracks to playlists.
pub(crate) fn draw_library_playlist_menu(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    playlists: &[Playlist],
    active_playlist_idx: usize,
    label: &str,
    ids: Vec<TrackId>,
    start_tid: Option<TrackId>,
) {
    if ui.button("Play").clicked() {
        action.play_library_tracks = Some((ids.clone(), start_tid));
        ui.close();
    }
    if ui.button("Add to Playback Queue").clicked() {
        action.queue_add = Some((ids.clone(), false));
        ui.close();
    }
    if ui.button("Queue Next").clicked() {
        action.queue_add = Some((ids.clone(), true));
        ui.close();
    }
    ui.separator();
    for (kind, txt) in [
        (AlbumContextAction::AddToCurrent, "Add to Current Playlist"),
        (AlbumContextAction::SendToCurrent, "Send to Current Playlist"),
        (AlbumContextAction::SendToNew, "Send to New Playlist"),
    ] {
        if ui.button(txt).clicked() {
            action.library_node_context = Some((kind, label.to_string(), ids.clone()));
            ui.close();
        }
    }
    let has_manual_targets = playlists.iter().any(|pl| pl.auto_query.is_none());
    if has_manual_targets {
        ui.menu_button("Send to Playlist", |ui| {
            for (p_idx, pl) in playlists.iter().enumerate() {
                if pl.auto_query.is_none() {
                    let item_label = if p_idx == active_playlist_idx {
                        format!("{} (Current)", pl.name)
                    } else {
                        pl.name.clone()
                    };
                    if ui.button(item_label).clicked() {
                        action.send_to_playlist = Some((p_idx, ids.clone()));
                        ui.close();
                    }
                }
            }
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneKind {
    AlbumList,
    AlbumGrid,
    PlaylistView,
    TrackProperties,
    Artwork,
    Spectrum,
    Console,
    Queue,
    Facets,
    Lyrics,
    VuMeter,
    RadioBrowser,
    Insights,
}

#[derive(Clone)]
pub(crate) struct DragTracksPayload {
    pub(crate) source_playlist_idx: Option<usize>,
    pub(crate) track_ids: Vec<TrackId>,
    pub(crate) label: String,
}

pub(crate) struct RustbarTileBehavior<'a> {
    pub(crate) app: &'a mut RustbarApp,
    pub(crate) action: &'a mut PendingAction,
    pub(crate) tokens: ThemeTokens,
}

impl<'a> Behavior<PaneKind> for RustbarTileBehavior<'a> {
    fn tab_title_for_pane(&mut self, pane: &PaneKind) -> WidgetText {
        match pane {
            PaneKind::AlbumList => "Album List".into(),
            PaneKind::AlbumGrid => "Album Grid".into(),
            PaneKind::PlaylistView => "Playlist".into(),
            PaneKind::TrackProperties => "Properties".into(),
            PaneKind::Artwork => "Artwork".into(),
            PaneKind::Spectrum => "Spectrum".into(),
            PaneKind::Console => "Console".into(),
            PaneKind::Queue => "Playback Queue".into(),
            PaneKind::Facets => "Facets".into(),
            PaneKind::Lyrics => "Lyrics".into(),
            PaneKind::VuMeter => "Meters & Scope".into(),
            PaneKind::RadioBrowser => "Radio Browser".into(),
            PaneKind::Insights => "Listening Insights".into(),
        }
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: self.app.layout_editing_mode,
            ..Default::default()
        }
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile_id: TileId, pane: &mut PaneKind) -> UiResponse {
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| match pane {
                PaneKind::AlbumList => album_list::show_album_list(self.app, self.action, ui),
                PaneKind::AlbumGrid => {
                    album_grid::show_album_grid(self.app, self.action, self.tokens, ui)
                }
                PaneKind::PlaylistView => {
                    playlist::show_playlist_view(self.app, self.action, self.tokens, ui)
                }
                PaneKind::TrackProperties => {
                    properties::show_properties(self.app, self.action, ui)
                }
                PaneKind::Artwork => visuals::show_artwork(self.app, ui),
                PaneKind::Spectrum => visuals::show_spectrum(self.app, self.tokens, ui),
                PaneKind::Console => visuals::show_console(self.app, ui),
                PaneKind::Queue => show_queue_pane(self.app, self.action, self.tokens, ui),
                PaneKind::Facets => show_facets_pane(self.app, self.action, ui),
                PaneKind::Lyrics => show_lyrics_pane(self.app, self.action, self.tokens, ui),
                PaneKind::VuMeter => show_vumeter_pane(self.app, self.tokens, ui),
                PaneKind::RadioBrowser => {
                    show_radio_browser_pane(self.app, self.action, self.tokens, ui)
                }
                PaneKind::Insights => show_insights_pane(self.app, self.action, self.tokens, ui),
            });
        UiResponse::None
    }
}

pub(crate) fn has_live_visualizer(tree: &Tree<PaneKind>) -> bool {
    tree.active_tiles().into_iter().any(|tid| {
        matches!(
            tree.tiles.get(tid),
            Some(Tile::Pane(PaneKind::Spectrum | PaneKind::VuMeter))
        )
    })
}

pub(crate) fn default_layout_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let album_list = tiles.insert_pane(PaneKind::AlbumList);
    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let properties = tiles.insert_pane(PaneKind::TrackProperties);
    let left_bottom = tiles.insert_tab_tile(vec![artwork, properties]);
    let left_col = tiles.insert_vertical_tile(vec![album_list, left_bottom]);

    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let console = tiles.insert_pane(PaneKind::Console);
    let right_bottom = tiles.insert_tab_tile(vec![spectrum, console]);
    let right_col = tiles.insert_vertical_tile(vec![playlist, right_bottom]);

    let root = tiles.insert_horizontal_tile(vec![left_col, right_col]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_facets_lyrics_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let facets = tiles.insert_pane(PaneKind::Facets);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![facets, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let vu = tiles.insert_pane(PaneKind::VuMeter);
    let right = tiles.insert_tab_tile(vec![lyrics, artwork, queue, vu]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_compact_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let vu = tiles.insert_pane(PaneKind::VuMeter);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let bottom = tiles.insert_tab_tile(vec![spectrum, vu, queue]);
    let root = tiles.insert_vertical_tile(vec![playlist, bottom]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}

pub(crate) fn preset_cover_grid_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let grid = tiles.insert_pane(PaneKind::AlbumGrid);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![grid, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let right = tiles.insert_tab_tile(vec![artwork, lyrics, queue]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("rustbar_layout"), root, tiles)
}
