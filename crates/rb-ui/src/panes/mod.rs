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
mod shared;
pub mod spectrum;
pub mod vumeter;

pub(crate) use crate::actions::{AlbumContextAction, PendingAction};
use crate::KassetteApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::WidgetText;
use egui_tiles::{Behavior, Tile, TileId, Tiles, UiResponse};
use facets::show_facets_pane;
use insights::show_insights_pane;
pub(crate) use layout::{
    LayoutPresetKind, active_visualizer_panes, default_layout_tree, pane_count_in_tree,
};
use lyrics::show_lyrics_pane;
use queue::show_queue_pane;
use radio::show_radio_browser_pane;
use serde::{Deserialize, Serialize};
pub(crate) use shared::{
    DragTracksPayload, block_library_os_drop, draw_library_playlist_menu, os_image_drop_state,
    pane_header_bar, rect_contains_os_pointer,
};
use vumeter::show_vumeter_pane;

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
            Self::AlbumList => crate::i18n::t("panes.album_list"),
            Self::AlbumGrid => crate::i18n::t("panes.album_grid"),
            Self::PlaylistView => crate::i18n::t("panes.playlist"),
            Self::Artwork => crate::i18n::t("panes.artwork"),
            Self::Spectrum => crate::i18n::t("panes.spectrum"),
            Self::Console => crate::i18n::t("panes.console"),
            Self::Queue => crate::i18n::t("panes.queue"),
            Self::Facets => crate::i18n::t("panes.facets"),
            Self::Lyrics => crate::i18n::t("panes.lyrics"),
            Self::VuMeter => crate::i18n::t("panes.vumeter"),
            Self::RadioBrowser => crate::i18n::t("panes.radio"),
            Self::Insights => crate::i18n::t("panes.insights"),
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

    /// Utility tool panes (Queue, Lyrics, Radio, Insights) dock on the right edge and tab together.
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
            PaneKind::Artwork => artwork::show_artwork(self.app, self.action, self.tokens, ui),
            PaneKind::Spectrum => spectrum::show_spectrum(self.app, self.action, self.tokens, ui),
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
