pub mod album_grid;
pub mod album_list;
pub mod artwork;
pub mod console;
pub mod facets;
pub mod insights;
pub mod lyrics;
pub mod playlist;
pub mod properties;
pub mod queue;
pub mod radio;
pub mod spectrum;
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

/// Rejects external OS file drops onto library panes (folders are only added in Preferences).
pub(crate) fn block_library_os_drop(
    ui: &egui::Ui,
    action: &mut PendingAction,
    pane_rect: egui::Rect,
    danger_col: egui::Color32,
) {
    if !ui.rect_contains_pointer(pane_rect) {
        return;
    }
    let (hovered, dropped) = ui.input(|i| (!i.raw.hovered_files.is_empty(), !i.raw.dropped_files.is_empty()));
    if hovered {
        ui.painter().rect_stroke(
            pane_rect.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, danger_col),
            egui::StrokeKind::Inside,
        );
    }
    if dropped {
        action.reject_library_os_drop = true;
    }
}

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

impl PaneKind {
    pub(crate) const ALL: [Self; 12] = [
        Self::AlbumList,
        Self::AlbumGrid,
        Self::PlaylistView,
        Self::Artwork,
        Self::Spectrum,
        Self::Console,
        Self::Queue,
        Self::Facets,
        Self::Lyrics,
        Self::VuMeter,
        Self::RadioBrowser,
        Self::Insights,
    ];

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::AlbumList => "Album List",
            Self::AlbumGrid => "Album Grid (Covers)",
            Self::PlaylistView => "Playlist",
            Self::TrackProperties => "Properties",
            Self::Artwork => "Artwork",
            Self::Spectrum => "Spectrum",
            Self::Console => "Console",
            Self::Queue => "Playback Queue",
            Self::Facets => "Facets Browser",
            Self::Lyrics => "Lyrics",
            Self::VuMeter => "Meters & Scope",
            Self::RadioBrowser => "Radio Browser",
            Self::Insights => "Listening Insights",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LayoutPresetKind {
    DefaultSplit,
    ModernCoverGrid,
    FacetsLyrics,
    Compact,
}

impl LayoutPresetKind {
    pub(crate) const ALL: [Self; 4] = [
        Self::DefaultSplit,
        Self::ModernCoverGrid,
        Self::FacetsLyrics,
        Self::Compact,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::DefaultSplit => "Default Split",
            Self::ModernCoverGrid => "Modern Cover Grid",
            Self::FacetsLyrics => "Facets + Lyrics",
            Self::Compact => "Compact Player",
        }
    }

    pub(crate) fn build_tree(self) -> Tree<PaneKind> {
        match self {
            Self::DefaultSplit => default_layout_tree(),
            Self::ModernCoverGrid => preset_cover_grid_tree(),
            Self::FacetsLyrics => preset_facets_lyrics_tree(),
            Self::Compact => preset_compact_tree(),
        }
    }
}

pub(crate) struct RustbarTileBehavior<'a> {
    pub(crate) app: &'a mut RustbarApp,
    pub(crate) action: &'a mut PendingAction,
    pub(crate) tokens: ThemeTokens,
    pub(crate) backdrop_rendered: bool,
}

impl<'a> Behavior<PaneKind> for RustbarTileBehavior<'a> {
    fn tab_title_for_pane(&mut self, pane: &PaneKind) -> WidgetText {
        pane.label().into()
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        self.tokens.header_fill(self.backdrop_rendered)
    }

    fn tab_bg_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<PaneKind>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Color32 {
        if state.active {
            self.tokens.surface_fill(self.backdrop_rendered)
        } else {
            egui::Color32::TRANSPARENT
        }
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: self.app.layout_editing_mode,
            ..Default::default()
        }
    }

    fn is_tab_closable(&self, tiles: &Tiles<PaneKind>, tile_id: TileId) -> bool {
        let pane_count = tiles
            .iter()
            .filter(|(_, t)| matches!(t, Tile::Pane(_)))
            .count();
        if pane_count <= 1 {
            return false;
        }
        match tiles.get(tile_id) {
            Some(Tile::Pane(PaneKind::Queue)) => true,
            Some(Tile::Pane(_)) => self.app.layout_editing_mode,
            _ => false,
        }
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile_id: TileId, pane: &mut PaneKind) -> UiResponse {
        let mut frame = egui::Frame::NONE.inner_margin(egui::Margin::same(6));
        if self.backdrop_rendered {
            frame = frame.fill(self.tokens.bg_glass_surface);
        }
        frame.show(ui, |ui| match pane {
                PaneKind::AlbumList => {
                    album_list::show_album_list(self.app, self.action, self.tokens, ui)
                }
                PaneKind::AlbumGrid => {
                    album_grid::show_album_grid(self.app, self.action, self.tokens, ui)
                }
                PaneKind::PlaylistView => {
                    playlist::show_playlist_view(self.app, self.action, self.tokens, ui)
                }
                PaneKind::TrackProperties => {}
                PaneKind::Artwork => artwork::show_artwork(self.app, self.tokens, ui),
                PaneKind::Spectrum => spectrum::show_spectrum(self.app, self.tokens, ui),
                PaneKind::Console => console::show_console(self.app, ui),
                PaneKind::Queue => show_queue_pane(self.app, self.action, self.tokens, ui),
                PaneKind::Facets => show_facets_pane(self.app, self.action, self.tokens, ui),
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

pub(crate) fn close_pane_in_tree(tree: &mut Tree<PaneKind>, kind: PaneKind) -> bool {
    let ids: Vec<TileId> = tree
        .tiles
        .iter()
        .filter_map(|(&tid, tile)| matches!(tile, Tile::Pane(k) if *k == kind).then_some(tid))
        .collect();
    let removed = !ids.is_empty();
    for tid in ids {
        tree.remove_recursively(tid);
    }
    removed
}

/// Returns `(has_spectrum, has_vu_meter)` among currently active (visible) tiles.
pub(crate) fn active_visualizer_panes(tree: &Tree<PaneKind>) -> (bool, bool) {
    let mut has_spec = false;
    let mut has_vu = false;
    for tid in tree.active_tiles() {
        match tree.tiles.get(tid) {
            Some(Tile::Pane(PaneKind::Spectrum)) => has_spec = true,
            Some(Tile::Pane(PaneKind::VuMeter)) => has_vu = true,
            _ => {}
        }
        if has_spec && has_vu {
            break;
        }
    }
    (has_spec, has_vu)
}

pub(crate) fn default_layout_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let album_list = tiles.insert_pane(PaneKind::AlbumList);
    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let left_col = tiles.insert_vertical_tile(vec![album_list, artwork]);

    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let console = tiles.insert_pane(PaneKind::Console);
    let right_bottom = tiles.insert_tab_tile(vec![spectrum, console]);
    let right_col = tiles.insert_vertical_tile(vec![playlist, right_bottom]);

    let root = tiles.insert_horizontal_tile(vec![left_col, right_col]);
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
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
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
}

pub(crate) fn preset_compact_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let spectrum = tiles.insert_pane(PaneKind::Spectrum);
    let vu = tiles.insert_pane(PaneKind::VuMeter);
    let queue = tiles.insert_pane(PaneKind::Queue);
    let bottom = tiles.insert_tab_tile(vec![spectrum, vu, queue]);
    let root = tiles.insert_vertical_tile(vec![playlist, bottom]);
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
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
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_pane_in_tree_removes_queue_pane() {
        let mut tree = preset_compact_tree();
        assert!(tree.tiles.iter().any(|(_, t)| matches!(t, Tile::Pane(PaneKind::Queue))));
        assert!(close_pane_in_tree(&mut tree, PaneKind::Queue));
        assert!(!tree.tiles.iter().any(|(_, t)| matches!(t, Tile::Pane(PaneKind::Queue))));
        assert!(!close_pane_in_tree(&mut tree, PaneKind::Queue));
    }
}
