pub mod album_grid;
pub mod album_list;
pub mod artwork;
pub mod console;
pub mod facets;
pub mod insights;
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
use egui_tiles::{Behavior, Container, LinearDir, Tile, TileId, Tiles, Tree, UiResponse};
use facets::show_facets_pane;
use insights::show_insights_pane;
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
    fn is_bottom_docked(&self) -> bool {
        matches!(self, Self::Spectrum | Self::Console | Self::VuMeter)
    }

    /// Utility tool panes (Queue, Lyrics, Radio, Insights) tab with peers or Artwork when opened.
    fn is_side_tool(&self) -> bool {
        matches!(
            self,
            Self::Queue | Self::Lyrics | Self::RadioBrowser | Self::Insights
        )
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

pub(crate) fn pane_count_in_tree(tree: &Tree<PaneKind>) -> usize {
    tree.tiles
        .iter()
        .filter(|(_, tile)| matches!(tile, Tile::Pane(_)))
        .count()
}

fn find_pane_id(tree: &Tree<PaneKind>, predicate: impl Fn(&PaneKind) -> bool) -> Option<TileId> {
    tree.tiles
        .iter()
        .find_map(|(&tid, tile)| match tile {
            Tile::Pane(k) if predicate(k) => Some(tid),
            _ => None,
        })
}

fn replace_tile_in_parent(tree: &mut Tree<PaneKind>, old_id: TileId, new_id: TileId) {
    if let Some(parent_id) = tree.tiles.parent_of(old_id)
        && let Some(Tile::Container(container)) = tree.tiles.get_mut(parent_id)
    {
        match container {
            Container::Linear(linear) => {
                if let Some(pos) = linear.children.iter().position(|&id| id == old_id) {
                    linear.children[pos] = new_id;
                    linear.shares.replace_with(old_id, new_id);
                    return;
                }
            }
            Container::Tabs(tabs) => {
                if let Some(pos) = tabs.children.iter().position(|&id| id == old_id) {
                    tabs.children[pos] = new_id;
                    if tabs.active == Some(old_id) {
                        tabs.active = Some(new_id);
                    }
                    return;
                }
            }
            Container::Grid(grid) => {
                let pos_opt = grid.children().position(|&id| id == old_id);
                if let Some(pos) = pos_opt {
                    let _ = grid.replace_at(pos, new_id);
                    return;
                }
            }
        }
    }
    if tree.root == Some(old_id) {
        tree.root = Some(new_id);
    }
}

fn tab_alongside_tile(tree: &mut Tree<PaneKind>, existing_id: TileId, kind: PaneKind) {
    let new_id = tree.tiles.insert_pane(kind);
    if let Some(parent_id) = tree.tiles.parent_of(existing_id)
        && let Some(Tile::Container(Container::Tabs(tabs))) = tree.tiles.get_mut(parent_id)
    {
        tabs.add_child(new_id);
        tabs.set_active(new_id);
        return;
    }
    // Create empty wrapper first so parent_of(existing_id) remains unambiguous during replacement.
    let tabs_id = tree.tiles.insert_tab_tile(Vec::new());
    replace_tile_in_parent(tree, existing_id, tabs_id);
    if let Some(Tile::Container(Container::Tabs(tabs))) = tree.tiles.get_mut(tabs_id) {
        tabs.add_child(existing_id);
        tabs.add_child(new_id);
        tabs.set_active(new_id);
    }
}

fn dock_below_playlist(tree: &mut Tree<PaneKind>, kind: PaneKind) -> bool {
    let Some(playlist_id) = find_pane_id(tree, |k| *k == PaneKind::PlaylistView) else {
        return false;
    };
    let new_id = tree.tiles.insert_pane(kind);
    if let Some(parent_id) = tree.tiles.parent_of(playlist_id)
        && let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(parent_id)
        && linear.dir == LinearDir::Vertical
        && let Some(pos) = linear.children.iter().position(|&id| id == playlist_id)
    {
        let pl_share = linear.shares[playlist_id];
        linear.children.insert(pos + 1, new_id);
        linear.shares.set_share(playlist_id, pl_share * 0.78);
        linear.shares.set_share(new_id, pl_share * 0.22);
        return true;
    }
    let vert_id = tree.tiles.insert_vertical_tile(Vec::new());
    replace_tile_in_parent(tree, playlist_id, vert_id);
    if let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(vert_id) {
        linear.add_child(playlist_id);
        linear.add_child(new_id);
        linear.shares.set_share(playlist_id, 0.78);
        linear.shares.set_share(new_id, 0.22);
    }
    true
}

pub(crate) fn add_pane_in_tree(tree: &mut Tree<PaneKind>, kind: PaneKind) {
    if kind.is_bottom_docked() {
        // Tab alongside an existing bottom-docked pane (Spectrum / Console / VuMeter) if present.
        if let Some(existing_id) = find_pane_id(tree, |k| k.is_bottom_docked()) {
            tab_alongside_tile(tree, existing_id, kind);
            return;
        }
        if dock_below_playlist(tree, kind) {
            return;
        }
    } else if kind.is_side_tool() {
        // Tab alongside another tool pane or Artwork (matching Cover Grid / Facets presets),
        // or dock cleanly below PlaylistView when no side target exists (e.g., Compact Player).
        if let Some(existing_id) =
            find_pane_id(tree, |k| k.is_side_tool() || *k == PaneKind::Artwork)
        {
            tab_alongside_tile(tree, existing_id, kind);
            return;
        }
        if dock_below_playlist(tree, kind) {
            return;
        }
    }

    let new_id = tree.tiles.insert_pane(kind);
    if let Some(root_id) = tree.root {
        if let Some(Tile::Container(c)) = tree.tiles.get_mut(root_id) {
            c.add_child(new_id);
            return;
        }
        let tabs = tree.tiles.insert_tab_tile(vec![root_id, new_id]);
        tree.root = Some(tabs);
    } else {
        tree.root = Some(new_id);
    }
}

pub(crate) fn toggle_pane_in_tree(tree: &mut Tree<PaneKind>, kind: PaneKind) {
    let exists = find_pane_id(tree, |k| *k == kind).is_some();
    if exists {
        if pane_count_in_tree(tree) > 1 {
            close_pane_in_tree(tree, kind);
        }
    } else {
        add_pane_in_tree(tree, kind);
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

    let root = tiles.insert_horizontal_tile(vec![left_col, playlist]);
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
    Tree::new(egui::Id::unique("kassette_layout"), playlist, tiles)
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
        let mut tree = preset_cover_grid_tree();
        assert!(tree.tiles.iter().any(|(_, t)| matches!(t, Tile::Pane(PaneKind::Queue))));
        assert!(close_pane_in_tree(&mut tree, PaneKind::Queue));
        assert!(!tree.tiles.iter().any(|(_, t)| matches!(t, Tile::Pane(PaneKind::Queue))));
        assert!(!close_pane_in_tree(&mut tree, PaneKind::Queue));
    }

    #[test]
    fn default_and_compact_presets_make_spectrum_and_console_opt_in() {
        let def = default_layout_tree();
        assert!(find_pane_id(&def, |k| *k == PaneKind::Spectrum).is_none());
        assert!(find_pane_id(&def, |k| *k == PaneKind::Console).is_none());
        assert!(find_pane_id(&def, |k| *k == PaneKind::PlaylistView).is_some());

        let compact = preset_compact_tree();
        assert_eq!(pane_count_in_tree(&compact), 1);
        assert!(find_pane_id(&compact, |k| *k == PaneKind::PlaylistView).is_some());
        assert!(find_pane_id(&compact, |k| *k == PaneKind::Spectrum).is_none());
        assert!(find_pane_id(&compact, |k| *k == PaneKind::Console).is_none());
    }

    #[test]
    fn toggle_bottom_panes_docks_below_playlist_and_tabs_siblings() {
        let mut tree = default_layout_tree();
        toggle_pane_in_tree(&mut tree, PaneKind::Spectrum);
        let spec_id = find_pane_id(&tree, |k| *k == PaneKind::Spectrum).expect("spectrum added");
        let spec_parent = tree.tiles.parent_of(spec_id).expect("parent linear");
        assert!(matches!(
            tree.tiles.get(spec_parent),
            Some(Tile::Container(Container::Linear(l))) if l.dir == LinearDir::Vertical
        ));

        toggle_pane_in_tree(&mut tree, PaneKind::Console);
        let con_id = find_pane_id(&tree, |k| *k == PaneKind::Console).expect("console added");
        let tabs_id = tree.tiles.parent_of(con_id).expect("tab container");
        assert_eq!(tree.tiles.parent_of(spec_id), Some(tabs_id));
        assert!(matches!(
            tree.tiles.get(tabs_id),
            Some(Tile::Container(Container::Tabs(_)))
        ));

        toggle_pane_in_tree(&mut tree, PaneKind::Console);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Console).is_none());
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Spectrum).is_some());

        toggle_pane_in_tree(&mut tree, PaneKind::Spectrum);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Spectrum).is_none());
    }

    #[test]
    fn toggle_side_tool_tabs_alongside_artwork_and_toggles_off() {
        let mut tree = default_layout_tree();
        let art_id = find_pane_id(&tree, |k| *k == PaneKind::Artwork).expect("artwork exists");

        toggle_pane_in_tree(&mut tree, PaneKind::Lyrics);
        let lyr_id = find_pane_id(&tree, |k| *k == PaneKind::Lyrics).expect("lyrics added");
        let tabs_id = tree.tiles.parent_of(lyr_id).expect("tabs wrapper");
        assert_eq!(tree.tiles.parent_of(art_id), Some(tabs_id));
        assert!(matches!(
            tree.tiles.get(tabs_id),
            Some(Tile::Container(Container::Tabs(_)))
        ));

        toggle_pane_in_tree(&mut tree, PaneKind::RadioBrowser);
        let rad_id = find_pane_id(&tree, |k| *k == PaneKind::RadioBrowser).expect("radio added");
        assert_eq!(tree.tiles.parent_of(rad_id), Some(tabs_id));

        toggle_pane_in_tree(&mut tree, PaneKind::Lyrics);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Lyrics).is_none());
    }

    #[test]
    fn toggle_does_not_close_sole_remaining_pane() {
        let mut tree = preset_compact_tree();
        toggle_pane_in_tree(&mut tree, PaneKind::PlaylistView);
        assert_eq!(pane_count_in_tree(&tree), 1);
    }
}
