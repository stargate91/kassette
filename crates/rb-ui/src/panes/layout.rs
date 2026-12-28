use super::PaneKind;
use crate::KassetteApp;
use crate::library_views::LibraryBrowserPaneMode;
use eframe::egui;
use egui_tiles::{Container, LinearDir, Tile, TileId, Tiles, Tree};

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
            Self::DefaultSplit => crate::i18n::t("layout.default_split"),
            Self::ModernCoverGrid => crate::i18n::t("layout.modern_cover_grid"),
            Self::FacetsLyrics => crate::i18n::t("layout.facets_lyrics"),
            Self::Compact => crate::i18n::t("layout.compact"),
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

    pub(crate) fn initial_library_mode(self) -> Option<LibraryBrowserPaneMode> {
        match self {
            Self::DefaultSplit => Some(LibraryBrowserPaneMode::Tree),
            Self::ModernCoverGrid => Some(LibraryBrowserPaneMode::Grid),
            Self::FacetsLyrics => Some(LibraryBrowserPaneMode::Facets),
            Self::Compact => None,
        }
    }

    pub(crate) fn apply(self, app: &mut KassetteApp) {
        app.tree = self.build_tree();
        app.visualizer_suspended_for_video = false;
        if let Some(mode) = self.initial_library_mode() {
            app.browser.pane_mode = mode;
        }
    }
}

pub(crate) fn pane_count_in_tree(tree: &Tree<PaneKind>) -> usize {
    tree.tiles
        .iter()
        .filter(|(_, tile)| matches!(tile, Tile::Pane(_)))
        .count()
}

fn find_pane_id(tree: &Tree<PaneKind>, predicate: impl Fn(&PaneKind) -> bool) -> Option<TileId> {
    tree.tiles.iter().find_map(|(&tid, tile)| match tile {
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

fn is_tile_on_right_side(tree: &Tree<PaneKind>, tile_id: TileId) -> bool {
    let mut cur = tile_id;
    let mut on_right = None;
    while let Some(parent_id) = tree.tiles.parent_of(cur) {
        if let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get(parent_id)
            && linear.dir == LinearDir::Horizontal
            && linear.children.len() >= 2
        {
            on_right = linear.children.last().map(|&last_id| cur == last_id);
        }
        cur = parent_id;
    }
    on_right.unwrap_or(false)
}

fn dock_right_edge(tree: &mut Tree<PaneKind>, kind: PaneKind) {
    let new_id = tree.tiles.insert_pane(kind);
    if let Some(root_id) = tree.root {
        if let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(root_id)
            && linear.dir == LinearDir::Horizontal
        {
            let existing_total: f32 = linear.children.iter().map(|&id| linear.shares[id]).sum();
            let base = if existing_total > 0.0 {
                existing_total
            } else {
                linear.children.len().max(1) as f32
            };
            linear.children.push(new_id);
            linear.shares.set_share(new_id, (base * 0.36).max(0.25));
            return;
        }
        let horiz_id = tree.tiles.insert_horizontal_tile(Vec::new());
        if let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(horiz_id) {
            linear.add_child(root_id);
            linear.add_child(new_id);
            linear.shares.set_share(root_id, 0.72);
            linear.shares.set_share(new_id, 0.28);
        }
        tree.root = Some(horiz_id);
    } else {
        tree.root = Some(new_id);
    }
}

pub(crate) fn add_pane_in_tree(tree: &mut Tree<PaneKind>, kind: PaneKind) {
    if kind.is_bottom_docked() {
        // Tab alongside an existing bottom-docked pane (Visualizer / Console) if present.
        if let Some(existing_id) = find_pane_id(tree, |k| k.is_bottom_docked()) {
            tab_alongside_tile(tree, existing_id, kind);
            return;
        }
        if dock_below_playlist(tree, kind) {
            return;
        }
    } else if kind.is_side_tool() {
        // Group side tools as tabs together, or with right-side Artwork (Cover Grid / Facets
        // presets), but never dock into a left-column Artwork tile (DefaultSplit).
        if let Some(existing_id) = find_pane_id(tree, |k| k.is_side_tool()) {
            tab_alongside_tile(tree, existing_id, kind);
            return;
        }
        if let Some(art_id) = find_pane_id(tree, |k| *k == PaneKind::Artwork)
            && is_tile_on_right_side(tree, art_id)
        {
            tab_alongside_tile(tree, art_id, kind);
            return;
        }
        dock_right_edge(tree, kind);
        return;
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

/// Returns whether a `Visualizer` tile is currently active (visible) in the dock tree.
pub(crate) fn has_active_visualizer_pane(tree: &Tree<PaneKind>) -> bool {
    tree.active_tiles()
        .into_iter()
        .any(|tid| matches!(tree.tiles.get(tid), Some(Tile::Pane(PaneKind::Visualizer))))
}

pub(crate) fn default_layout_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let library = tiles.insert_pane(PaneKind::Library);
    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let left_col = tiles.insert_vertical_tile(vec![library, artwork]);

    let playlist = tiles.insert_pane(PaneKind::PlaylistView);

    let root = tiles.insert_horizontal_tile(vec![left_col, playlist]);
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
}

fn preset_facets_lyrics_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let library = tiles.insert_pane(PaneKind::Library);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![library, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let visualizer = tiles.insert_pane(PaneKind::Visualizer);
    let right = tiles.insert_tab_tile(vec![lyrics, artwork, visualizer]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
}

fn preset_compact_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    Tree::new(egui::Id::unique("kassette_layout"), playlist, tiles)
}

fn preset_cover_grid_tree() -> Tree<PaneKind> {
    let mut tiles = Tiles::default();
    let library = tiles.insert_pane(PaneKind::Library);
    let playlist = tiles.insert_pane(PaneKind::PlaylistView);
    let left = tiles.insert_vertical_tile(vec![library, playlist]);

    let artwork = tiles.insert_pane(PaneKind::Artwork);
    let lyrics = tiles.insert_pane(PaneKind::Lyrics);
    let right = tiles.insert_tab_tile(vec![artwork, lyrics]);

    let root = tiles.insert_horizontal_tile(vec![left, right]);
    Tree::new(egui::Id::unique("kassette_layout"), root, tiles)
}

impl KassetteApp {
    pub(crate) fn toggle_pane_kind(&mut self, kind: PaneKind) {
        if kind == PaneKind::Visualizer {
            self.visualizer_suspended_for_video = false;
        }
        toggle_pane_in_tree(&mut self.tree, kind);
    }

    pub(crate) fn has_pane(&self, kind: PaneKind) -> bool {
        self.tree
            .tiles
            .iter()
            .any(|(_, tile)| matches!(tile, Tile::Pane(k) if *k == kind))
    }

    pub(crate) fn close_pane_kind(&mut self, kind: PaneKind) -> bool {
        close_pane_in_tree(&mut self.tree, kind)
    }

    pub(crate) fn sync_visualizer_video_visibility(&mut self) {
        let video_active =
            self.mpv.has_video() || (self.visualizer_suspended_for_video && self.mpv.is_active());
        self.sync_visualizer_video_visibility_for(video_active);
    }

    pub(crate) fn sync_visualizer_video_visibility_for(&mut self, video_active: bool) {
        if video_active == self.last_video_playback_active {
            return;
        }
        self.last_video_playback_active = video_active;
        if video_active {
            if self.has_pane(PaneKind::Visualizer)
                && pane_count_in_tree(&self.tree) > 1
                && self.close_pane_kind(PaneKind::Visualizer)
            {
                self.visualizer_suspended_for_video = true;
            }
        } else if self.visualizer_suspended_for_video {
            self.visualizer_suspended_for_video = false;
            if !self.has_pane(PaneKind::Visualizer) {
                add_pane_in_tree(&mut self.tree, PaneKind::Visualizer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_compact_presets_make_visualizer_and_console_opt_in() {
        let def = default_layout_tree();
        assert!(find_pane_id(&def, |k| *k == PaneKind::Visualizer).is_none());
        assert!(find_pane_id(&def, |k| *k == PaneKind::Console).is_none());
        assert!(find_pane_id(&def, |k| *k == PaneKind::PlaylistView).is_some());

        let compact = preset_compact_tree();
        assert_eq!(pane_count_in_tree(&compact), 1);
        assert!(find_pane_id(&compact, |k| *k == PaneKind::PlaylistView).is_some());
        assert!(find_pane_id(&compact, |k| *k == PaneKind::Visualizer).is_none());
        assert!(find_pane_id(&compact, |k| *k == PaneKind::Console).is_none());
    }

    #[test]
    fn toggle_bottom_panes_docks_below_playlist_and_tabs_siblings() {
        let mut tree = default_layout_tree();
        toggle_pane_in_tree(&mut tree, PaneKind::Visualizer);
        let viz_id = find_pane_id(&tree, |k| *k == PaneKind::Visualizer).expect("visualizer added");
        let viz_parent = tree.tiles.parent_of(viz_id).expect("parent linear");
        assert!(matches!(
            tree.tiles.get(viz_parent),
            Some(Tile::Container(Container::Linear(l))) if l.dir == LinearDir::Vertical
        ));

        toggle_pane_in_tree(&mut tree, PaneKind::Console);
        let con_id = find_pane_id(&tree, |k| *k == PaneKind::Console).expect("console added");
        let tabs_id = tree.tiles.parent_of(con_id).expect("tab container");
        assert_eq!(tree.tiles.parent_of(viz_id), Some(tabs_id));
        assert!(matches!(
            tree.tiles.get(tabs_id),
            Some(Tile::Container(Container::Tabs(_)))
        ));

        toggle_pane_in_tree(&mut tree, PaneKind::Console);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Console).is_none());
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Visualizer).is_some());

        toggle_pane_in_tree(&mut tree, PaneKind::Visualizer);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Visualizer).is_none());
    }

    #[test]
    fn toggle_side_tools_dock_on_right_edge_without_covering_left_artwork() {
        let mut tree = default_layout_tree();
        let art_id = find_pane_id(&tree, |k| *k == PaneKind::Artwork).expect("artwork exists");
        let orig_art_parent = tree.tiles.parent_of(art_id);

        toggle_pane_in_tree(&mut tree, PaneKind::Lyrics);
        let lyr_id = find_pane_id(&tree, |k| *k == PaneKind::Lyrics).expect("lyrics added");
        assert_eq!(tree.tiles.parent_of(art_id), orig_art_parent);
        assert!(is_tile_on_right_side(&tree, lyr_id));
        assert!(!is_tile_on_right_side(&tree, art_id));

        toggle_pane_in_tree(&mut tree, PaneKind::RadioBrowser);
        let rad_id = find_pane_id(&tree, |k| *k == PaneKind::RadioBrowser).expect("radio added");
        let tabs_id = tree.tiles.parent_of(rad_id).expect("tabs wrapper");
        assert_eq!(tree.tiles.parent_of(lyr_id), Some(tabs_id));
        assert!(matches!(
            tree.tiles.get(tabs_id),
            Some(Tile::Container(Container::Tabs(_)))
        ));
        assert_eq!(tree.tiles.parent_of(art_id), orig_art_parent);

        toggle_pane_in_tree(&mut tree, PaneKind::Lyrics);
        assert!(find_pane_id(&tree, |k| *k == PaneKind::Lyrics).is_none());
    }

    #[test]
    fn side_tool_tabs_with_right_artwork_or_splits_compact_to_right() {
        let mut grid_tree = preset_cover_grid_tree();
        close_pane_in_tree(&mut grid_tree, PaneKind::Lyrics);
        let art_id = find_pane_id(&grid_tree, |k| *k == PaneKind::Artwork).expect("right artwork");
        assert!(is_tile_on_right_side(&grid_tree, art_id));

        toggle_pane_in_tree(&mut grid_tree, PaneKind::RadioBrowser);
        let rad_id = find_pane_id(&grid_tree, |k| *k == PaneKind::RadioBrowser).expect("radio added");
        assert_eq!(
            grid_tree.tiles.parent_of(rad_id),
            grid_tree.tiles.parent_of(art_id)
        );

        let mut compact = preset_compact_tree();
        toggle_pane_in_tree(&mut compact, PaneKind::RadioBrowser);
        let c_rad_id =
            find_pane_id(&compact, |k| *k == PaneKind::RadioBrowser).expect("compact radio added");
        assert!(is_tile_on_right_side(&compact, c_rad_id));
    }

    #[test]
    fn toggle_does_not_close_sole_remaining_pane() {
        let mut tree = preset_compact_tree();
        toggle_pane_in_tree(&mut tree, PaneKind::PlaylistView);
        assert_eq!(pane_count_in_tree(&tree), 1);
    }

    #[test]
    fn visualizer_auto_hides_on_video_and_restores_on_audio_without_losing_state() {
        let tmp = std::env::temp_dir().join(format!(
            "kassette_viz_video_hide_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ctx = egui::Context::default();
        let mut app =
            KassetteApp::new_for_test(&ctx, tmp.join("library.db"), Vec::new(), false, None);

        // 1. Visualizer disabled initially -> video start & audio return leave it closed.
        assert!(!app.has_pane(PaneKind::Visualizer));
        app.sync_visualizer_video_visibility_for(true);
        assert!(!app.has_pane(PaneKind::Visualizer));
        assert!(!app.visualizer_suspended_for_video);
        app.sync_visualizer_video_visibility_for(false);
        assert!(!app.has_pane(PaneKind::Visualizer));

        // 2. Visualizer enabled -> video hides it cleanly; audio return restores it.
        app.toggle_pane_kind(PaneKind::Visualizer);
        assert!(app.has_pane(PaneKind::Visualizer));
        app.sync_visualizer_video_visibility_for(true);
        assert!(!app.has_pane(PaneKind::Visualizer));
        assert!(app.visualizer_suspended_for_video);

        // Calling repeatedly while video continues does not re-fight manual pane toggling.
        app.toggle_pane_kind(PaneKind::Visualizer);
        assert!(app.has_pane(PaneKind::Visualizer));
        assert!(!app.visualizer_suspended_for_video);
        app.sync_visualizer_video_visibility_for(true);
        assert!(app.has_pane(PaneKind::Visualizer));

        // Transitioning cleanly from audio -> video hides open Visualizer, then audio restores it.
        app.last_video_playback_active = false;
        app.sync_visualizer_video_visibility_for(true);
        assert!(!app.has_pane(PaneKind::Visualizer));
        assert!(app.visualizer_suspended_for_video);
        app.sync_visualizer_video_visibility_for(false);
        assert!(app.has_pane(PaneKind::Visualizer));
        assert!(!app.visualizer_suspended_for_video);

        drop(app);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

