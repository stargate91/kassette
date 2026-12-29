mod build;
mod cache;
mod filter;

pub(crate) use build::{build_library_tree, format_library_track_tooltip};
pub(crate) use cache::{FlatLibraryRow, LibraryTreeCache, resolve_tree_node};

use rb_core::TrackId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LibraryViewMode {
    #[default]
    ArtistAlbum,
    Album,
    Artist,
    Genre,
    Year,
    FolderStructure,
}

impl LibraryViewMode {
    pub const ALL: [Self; 6] = [
        Self::ArtistAlbum,
        Self::Album,
        Self::Artist,
        Self::Genre,
        Self::Year,
        Self::FolderStructure,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ArtistAlbum => crate::i18n::t("enums.lib_view_artist_album"),
            Self::Album => crate::i18n::t("enums.lib_view_album"),
            Self::Artist => crate::i18n::t("enums.lib_view_artist"),
            Self::Genre => crate::i18n::t("enums.lib_view_genre"),
            Self::Year => crate::i18n::t("enums.lib_view_year"),
            Self::FolderStructure => crate::i18n::t("enums.lib_view_folder"),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LibraryTreeNode {
    pub(crate) label: String,
    pub(crate) key: String,
    pub(crate) track_id: Option<TrackId>,
    pub(crate) filter_artist_album: Option<(String, Option<String>)>,
    pub(crate) track_ids: Arc<Vec<TrackId>>,
    pub(crate) children: Vec<LibraryTreeNode>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use super::filter::filter_library_tree;
    use crate::album_cards::build_album_cards;
    use crate::library_catalog::{
        resolve_library_artists, track_matches_album_filter_with_buf, tracks_matching_album,
    };
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track};
    use std::collections::HashMap;
    use std::path::PathBuf;

    pub(crate) fn make_test_track(id: i64, artist: &str, album: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", artist);
        if !album.is_empty() {
            tags.set_single("ALBUM", album);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn build_album_tree_and_matching_handles_single_tracks() {
        let tracks = vec![
            make_test_track(1, "Autechre", "Amber"),
            make_test_track(2, "Autechre", ""),
            make_test_track(3, "Boards of Canada", "Geogaddi"),
        ];
        let tree = build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].label, "Autechre");
        assert_eq!(tree[0].children.len(), 2);
        assert_eq!(tree[0].children[0].label, "Amber");
        assert_eq!(tree[0].children[0].track_ids.len(), 1);
        assert_eq!(tree[0].children[1].label, "[Single Tracks]");
        assert_eq!(tree[0].children[1].track_ids.len(), 1);
        assert_eq!(
            tracks_matching_album(&tracks, "autechre", Some("[Single Tracks]")),
            vec![TrackId(2)]
        );
    }

    #[test]
    fn library_tree_supports_folder_genre_year_and_artist_album() {
        let mut t1 = make_test_track(1, "Deepbass", "INTRA03");
        t1.path = PathBuf::from(r"C:\Music\Techno\Deepbass\01.flac");
        t1.tags.set_single("GENRE", "Techno");
        t1.tags.set_single("DATE", "2026-05-01");

        let mut t2 = make_test_track(2, "Burial", "Untrue");
        t2.path = PathBuf::from(r"C:\Music\Dubstep\Burial\01.flac");
        t2.tags.set_single("GENRE", "Dubstep");
        t2.tags.set_single("DATE", "2007");

        let tracks = vec![t1, t2];
        let roots = vec![PathBuf::from(r"C:\Music")];

        let dir_tree = build_library_tree(&tracks, LibraryViewMode::FolderStructure, &roots);
        assert_eq!(dir_tree.len(), 1);
        assert_eq!(dir_tree[0].label, "Music");
        assert_eq!(dir_tree[0].track_ids.as_slice(), &[TrackId(2), TrackId(1)]);
        assert_eq!(dir_tree[0].children.len(), 2);
        assert_eq!(dir_tree[0].children[0].label, "Dubstep");
        assert_eq!(dir_tree[0].children[1].label, "Techno");
        // Expanding the leaf album folder reveals the actual audio file leaf.
        let deepbass_folder = &dir_tree[0].children[1].children[0];
        assert_eq!(deepbass_folder.label, "Deepbass");
        assert_eq!(deepbass_folder.children.len(), 1);
        assert_eq!(deepbass_folder.children[0].track_id, Some(TrackId(1)));
        assert_eq!(deepbass_folder.children[0].label, "01.flac");

        let filtered = filter_library_tree(
            &dir_tree,
            "Untrue",
            &tracks,
            &HashMap::from([(TrackId(1), 0), (TrackId(2), 1)]),
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].track_ids.as_slice(), &[TrackId(2)]);

        let genre_tree = build_library_tree(&tracks, LibraryViewMode::Genre, &roots);
        assert_eq!(genre_tree[0].label, "Dubstep");
        assert_eq!(genre_tree[1].label, "Techno");
        assert_eq!(genre_tree[0].children[0].children[0].track_id, Some(TrackId(2)));

        let year_tree = build_library_tree(&tracks, LibraryViewMode::Year, &roots);
        assert_eq!(year_tree[0].label, "2026");
        assert_eq!(year_tree[1].label, "2007");
    }

    #[test]
    fn multi_artist_and_genre_expand_in_library_tree_and_matching() {
        let mut t = make_test_track(10, "", "Split EP");
        t.tags.set_multi("ARTIST", "Artist1; Artist2");
        t.tags.set_multi("GENRE", "Techno; Ambient");

        let artists = resolve_library_artists(&t);
        assert_eq!(artists, vec!["Artist1", "Artist2"]);
        assert_eq!(rb_titlefmt::resolve_field("artist", &t).text, "Artist1, Artist2");

        let tree = build_library_tree(&[t.clone()], LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].label, "Artist1");
        assert_eq!(tree[1].label, "Artist2");
        let mut buf = String::with_capacity(64);
        assert!(track_matches_album_filter_with_buf(
            &t,
            "Artist2",
            Some("Split EP"),
            &mut buf,
        ));
        assert!(track_matches_album_filter_with_buf(
            &t,
            "Artist1, Artist2",
            Some("Split EP"),
            &mut buf,
        ));

        let genre_tree = build_library_tree(&[t], LibraryViewMode::Genre, &[]);
        assert_eq!(genre_tree.len(), 2);
        assert_eq!(genre_tree[0].label, "Ambient");
        assert_eq!(genre_tree[1].label, "Techno");
    }

    #[test]
    fn non_library_tracks_are_excluded_from_all_library_builders() {
        let lib = make_test_track(1, "Autechre", "Amber");
        let mut ext = make_test_track(2, "External", "AdHoc");
        ext.in_library = false;

        let tracks = vec![lib, ext];
        let tree = build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].label, "Autechre");

        let cards = build_album_cards(&tracks);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].album, "Amber");

        assert!(tracks_matching_album(&tracks, "External", Some("AdHoc")).is_empty());
    }

    #[test]
    fn tree_cache_flattens_expands_and_filters_without_ui() {
        let tracks = vec![
            make_test_track(1, "Autechre", "Amber"),
            make_test_track(2, "Autechre", "Tri Repetae"),
            make_test_track(3, "Burial", "Untrue"),
        ];
        let track_index = HashMap::from([(TrackId(1), 0), (TrackId(2), 1), (TrackId(3), 2)]);
        let tree = Arc::new(build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]));
        let all_ids = Arc::new(vec![TrackId(1), TrackId(2), TrackId(3)]);
        let mut cache = LibraryTreeCache::default();

        // Collapsed by default: only 2 top-level artists
        let nodes = cache.resolve_nodes(&tree, "", &tracks, &track_index);
        cache.ensure_flat(&nodes, &all_ids, false);
        assert_eq!(cache.flat_rows.len(), 2);

        // Expand first artist -> reveals its 2 album nodes
        let autechre_key = resolve_tree_node(&nodes, cache.flat_rows[0].indices.as_slice())
            .unwrap()
            .key
            .clone();
        cache.toggle_expanded(autechre_key, false);
        cache.ensure_flat(&nodes, &all_ids, false);
        assert_eq!(cache.flat_rows.len(), 4);

        // Album-label filter expands ancestor (Burial -> Untrue) and stops at direct match
        let filtered = cache.resolve_nodes(&tree, "Untrue", &tracks, &track_index);
        cache.ensure_flat(&filtered, &all_ids, true);
        assert_eq!(cache.flat_rows.len(), 2);
        let untrue_node = resolve_tree_node(&filtered, cache.flat_rows[1].indices.as_slice()).unwrap();
        assert_eq!(untrue_node.label, "Untrue");
        let untrue_key = untrue_node.key.clone();

        // User can still expand/collapse direct matches during filtering without mutating pre-search state
        cache.toggle_expanded(untrue_key, true);
        cache.ensure_flat(&filtered, &all_ids, true);
        assert_eq!(cache.flat_rows.len(), 3);
        let leaf = resolve_tree_node(&filtered, cache.flat_rows[2].indices.as_slice()).unwrap();
        assert_eq!(leaf.track_id, Some(TrackId(3)));

        // Leaf-level filter within budget auto-expands all the way to the matching track
        let leaf_filtered = cache.resolve_nodes(&tree, "3.flac", &tracks, &track_index);
        cache.ensure_flat(&leaf_filtered, &all_ids, true);
        assert_eq!(cache.flat_rows.len(), 3);
        assert_eq!(
            resolve_tree_node(&leaf_filtered, cache.flat_rows[2].indices.as_slice())
                .unwrap()
                .track_id,
            Some(TrackId(3))
        );

        // Clearing search restores pre-search expansion state (4 rows: Autechre expanded, Burial collapsed)
        let restored = cache.resolve_nodes(&tree, "", &tracks, &track_index);
        cache.ensure_flat(&restored, &all_ids, false);
        assert_eq!(cache.flat_rows.len(), 4);
    }

    #[test]
    fn tree_filter_caps_auto_expand_when_many_matches_exist() {
        let count = cache::AUTO_EXPAND_MAX_ROWS + 40;
        let mut tracks = Vec::with_capacity(count);
        let mut track_index = HashMap::with_capacity(count);
        let mut all_ids = Vec::with_capacity(count);
        for i in 0..count {
            let mut t = make_test_track(i as i64 + 1, &format!("Artist {i:03}"), "LP");
            t.tags.set_single("TITLE", "SpecificTagMatch");
            all_ids.push(t.id);
            track_index.insert(t.id, i);
            tracks.push(t);
        }
        let tree = Arc::new(build_library_tree(&tracks, LibraryViewMode::ArtistAlbum, &[]));
        let all_ids = Arc::new(all_ids);
        let mut cache = LibraryTreeCache::default();

        let filtered = cache.resolve_nodes(&tree, "SpecificTagMatch", &tracks, &track_index);
        cache.ensure_flat(&filtered, &all_ids, true);
        // Even though every track matched a specific query, auto-expand must not expand all albums/tracks.
        assert_eq!(cache.flat_rows.len(), count);
        assert!(cache.filter_expanded_keys.is_empty());
    }
}

