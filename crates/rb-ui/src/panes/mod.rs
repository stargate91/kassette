pub mod album_grid;
pub mod album_list;
pub mod artwork;
pub mod console;
pub mod facets;
pub mod insights;
pub mod layout;
pub mod lyrics;
pub mod playlist;
pub mod queue;
pub mod radio;
pub mod spectrum;
pub mod vumeter;

pub(crate) use crate::actions::{AlbumContextAction, PendingAction};
use crate::KassetteApp;
use crate::icons::{IconKind, icon_button};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Vec2, WidgetText};
use egui_tiles::{Behavior, Tile, TileId, Tiles, UiResponse};
use facets::show_facets_pane;
use insights::show_insights_pane;
pub(crate) use layout::{
    LayoutPresetKind, active_visualizer_panes, add_pane_in_tree, close_pane_in_tree,
    default_layout_tree, pane_count_in_tree, toggle_pane_in_tree,
};
use lyrics::show_lyrics_pane;
use queue::show_queue_pane;
use radio::show_radio_browser_pane;
use rb_core::{Playlist, TrackId};
use serde::{Deserialize, Serialize};
use vumeter::show_vumeter_pane;

/// Returns `(hovered_images, dropped_image_paths)` for OS file drags containing supported images.
pub(crate) fn os_image_drop_state(ui: &egui::Ui) -> (bool, Vec<std::path::PathBuf>) {
    ui.input(|i| {
        let hovered = i.raw.hovered_files.iter().any(|f| {
            f.path
                .as_deref()
                .is_some_and(rb_library::artist_art::is_supported_image)
                || f.mime.starts_with("image/")
        });
        let dropped: Vec<std::path::PathBuf> = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| rb_library::artist_art::is_supported_image(p))
            .collect();
        (hovered, dropped)
    })
}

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
        action.library.reject_library_os_drop = true;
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
        action.library.play_library_tracks = Some((ids.clone(), start_tid));
        ui.close();
    }
    if ui.button("Add to Playback Queue").clicked() {
        action.queue.queue_add = Some((ids.clone(), false));
        ui.close();
    }
    if ui.button("Queue Next").clicked() {
        action.queue.queue_add = Some((ids.clone(), true));
        ui.close();
    }
    ui.separator();
    for (kind, txt) in [
        (AlbumContextAction::AddToCurrent, "Add to Current Playlist"),
        (AlbumContextAction::SendToCurrent, "Send to Current Playlist"),
        (AlbumContextAction::SendToNew, "Send to New Playlist"),
    ] {
        if ui.button(txt).clicked() {
            action.library.library_node_context = Some((kind, label.to_string(), ids.clone()));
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
                        action.playlist.send_to_playlist = Some((p_idx, ids.clone()));
                        ui.close();
                    }
                }
            }
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneKind {
    AlbumList,
    AlbumGrid,
    PlaylistView,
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

    pub(crate) const PRIMARY: [Self; 5] = [
        Self::PlaylistView,
        Self::AlbumList,
        Self::AlbumGrid,
        Self::Facets,
        Self::Artwork,
    ];

    pub(crate) const AUXILIARY: [Self; 7] = [
        Self::Spectrum,
        Self::VuMeter,
        Self::Queue,
        Self::Lyrics,
        Self::RadioBrowser,
        Self::Insights,
        Self::Console,
    ];

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::AlbumList => "Album List",
            Self::AlbumGrid => "Cover Grid (Albums / Artists)",
            Self::PlaylistView => "Playlist",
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

    /// Auxiliary/tool panes can be closed directly without entering Layout Editing Mode.
    pub(crate) fn is_auxiliary(&self) -> bool {
        matches!(
            self,
            Self::Spectrum
                | Self::Console
                | Self::Queue
                | Self::Lyrics
                | Self::VuMeter
                | Self::RadioBrowser
                | Self::Insights
        )
    }

    /// Visualizers and Console dock below the playlist view and group together as tabs.
    pub(super) fn is_bottom_docked(&self) -> bool {
        matches!(self, Self::Spectrum | Self::Console | Self::VuMeter)
    }

    /// Utility tool panes (Queue, Lyrics, Radio, Insights) tab with peers or Artwork when opened.
    pub(super) fn is_side_tool(&self) -> bool {
        matches!(
            self,
            Self::Queue | Self::Lyrics | Self::RadioBrowser | Self::Insights
        )
    }
}

pub(crate) struct KassetteTileBehavior<'a> {
    pub(crate) app: &'a mut KassetteApp,
    pub(crate) action: &'a mut PendingAction,
    pub(crate) tokens: ThemeTokens,
    pub(crate) backdrop_rendered: bool,
}

impl<'a> Behavior<PaneKind> for KassetteTileBehavior<'a> {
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
            Some(Tile::Pane(kind)) => kind.is_auxiliary() || self.app.layout_editing_mode,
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
                PaneKind::Artwork => artwork::show_artwork(self.app, self.tokens, ui),
                PaneKind::Spectrum => {
                    spectrum::show_spectrum(self.app, self.action, self.tokens, ui)
                }
                PaneKind::Console => console::show_console(self.app, self.action, self.tokens, ui),
                PaneKind::Queue => show_queue_pane(self.app, self.action, self.tokens, ui),
                PaneKind::Facets => show_facets_pane(self.app, self.action, self.tokens, ui),
                PaneKind::Lyrics => show_lyrics_pane(self.app, self.action, self.tokens, ui),
                PaneKind::VuMeter => show_vumeter_pane(self.app, self.action, self.tokens, ui),
                PaneKind::RadioBrowser => {
                    show_radio_browser_pane(self.app, self.action, self.tokens, ui)
                }
                PaneKind::Insights => show_insights_pane(self.app, self.action, self.tokens, ui),
            });
        UiResponse::None
    }
}

/// Renders the inline close icon button inside an existing header strip layout.
pub(crate) fn pane_close_icon(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    kind: PaneKind,
) {
    let tooltip = format!("Close {}", kind.label());
    if icon_button(
        ui,
        IconKind::Close,
        Vec2::splat(18.0),
        &tooltip,
        false,
        tokens.text_muted,
    )
    .clicked()
    {
        action.tools.close_pane = Some(kind);
    }
}

/// Draws a right-aligned close icon button inside an auxiliary pane's header bar.
pub(crate) fn pane_close_button(
    ui: &mut egui::Ui,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    kind: PaneKind,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        pane_close_icon(ui, action, tokens, kind);
    });
}

impl KassetteApp {
    pub(crate) fn add_pane_to_tree(&mut self, kind: PaneKind) {
        add_pane_in_tree(&mut self.tree, kind);
    }

    pub(crate) fn toggle_pane_kind(&mut self, kind: PaneKind) {
        toggle_pane_in_tree(&mut self.tree, kind);
    }

    pub(crate) fn focus_or_open_pane(&mut self, kind: PaneKind) {
        if !self
            .tree
            .make_active(|_, tile| matches!(tile, Tile::Pane(k) if *k == kind))
        {
            self.add_pane_to_tree(kind);
        }
    }

    pub(crate) fn has_pane(&self, kind: PaneKind) -> bool {
        self.tree
            .tiles
            .iter()
            .any(|(_, tile)| matches!(tile, Tile::Pane(k) if *k == kind))
    }

    pub(crate) fn is_pane_visible(&self, kind: PaneKind) -> bool {
        self.tree
            .active_tiles()
            .into_iter()
            .any(|tid| matches!(self.tree.tiles.get(tid), Some(Tile::Pane(k)) if *k == kind))
    }

    pub(crate) fn close_pane_kind(&mut self, kind: PaneKind) -> bool {
        close_pane_in_tree(&mut self.tree, kind)
    }

    pub(crate) fn toggle_queue_view(&mut self) {
        if self.is_pane_visible(PaneKind::Queue) {
            self.close_pane_kind(PaneKind::Queue);
            self.modals.queue_popover_open = false;
        } else if self.has_pane(PaneKind::Queue) {
            self.focus_or_open_pane(PaneKind::Queue);
        } else {
            self.modals.queue_popover_open = !self.modals.queue_popover_open;
        }
    }
}
