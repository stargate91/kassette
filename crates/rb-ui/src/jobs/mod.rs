mod album_art;
mod artist_backdrop;
mod audio;
mod db_writer;
mod handlers;
mod identification;
mod library;
mod lyrics;
mod radio;
mod runtime;
mod scrobble;
mod tagging;
mod ui_cache;

pub(crate) use album_art::{ArtworkRequest, ArtworkSender, spawn_artwork_workers};
pub(crate) use artist_backdrop::{
    BackdropSource, spawn_fetch_artist_art, spawn_load_artist_image, spawn_load_backdrop,
    spawn_save_artist_images, spawn_scan_artist_art_folder,
};
pub(crate) use audio::{
    spawn_album_rg_scan, spawn_converter, spawn_dr_analysis, spawn_list_output_devices,
    spawn_load_waveform, spawn_track_rg_scan,
};
pub(crate) use db_writer::{DbWriteMsg, spawn_playlist_writer};
pub(crate) use identification::{
    spawn_acoustid_identify, spawn_mb_apply, spawn_mb_detail, spawn_mb_search,
};
pub(crate) use library::{
    spawn_directory_scan, spawn_import_paths, spawn_incremental_library_scan,
};
pub(crate) use lyrics::{spawn_load_local_lyrics, spawn_lyrics_fetch};
pub(crate) use radio::spawn_radio_search;
pub(crate) use runtime::send_bg;
pub(crate) use scrobble::{ScrobbleCmd, spawn_scrobble_worker};
pub(crate) use tagging::{spawn_cover_embed, spawn_file_ops, spawn_tag_updates};
pub(crate) use ui_cache::{
    spawn_build_accent_icons, spawn_rebuild_album_cards, spawn_rebuild_album_tree,
    spawn_rebuild_facets, spawn_rebuild_insights,
};

use crate::album_cards::AlbumCard;
use crate::artist_art::ArtistImageKey;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::FileDialogTarget;
use crate::library_tree::LibraryTreeNode;
use egui::ColorImage;
use rb_core::{Track, TrackId};
use rb_library::ScanStats;
use rb_library::artist_art::ArtistArtIndex;
use rb_services::insights::ListeningInsights;
use rb_services::lyrics::LyricLine;
use rb_services::musicbrainz::MbReleaseCandidate;
use rb_services::radio::RadioStation;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) enum BgJobMsg {
    ScanDone {
        stats: ScanStats,
        tracks: Vec<Track>,
    },
    ReplayGainDone {
        track: Track,
    },
    AlbumReplayGainDone {
        tracks: Vec<Track>,
    },
    WaveformDone {
        track_id: TrackId,
        peaks: Vec<f32>,
    },
    WaveformFailed {
        track_id: TrackId,
    },
    ThumbArtworkDone {
        key: Arc<ArtworkKey>,
        image: Option<ColorImage>,
        dominant_rgb: Option<[u8; 3]>,
    },
    FullArtworkDone {
        track_id: TrackId,
        image: Option<ColorImage>,
    },
    BackdropLoaded {
        generation: u64,
        image: Option<ColorImage>,
        accent_rgb: Option<[u8; 3]>,
        error: Option<String>,
    },
    ArtistImageLoaded {
        key: ArtistImageKey,
        image: Option<ColorImage>,
    },
    ArtistArtIndexReady {
        gen_id: u64,
        index: ArtistArtIndex,
    },
    ArtistArtSaved {
        artist: String,
        saved_paths: Vec<PathBuf>,
        errors: Vec<String>,
    },
    ArtistArtFetched {
        artist: String,
        saved_path: Option<PathBuf>,
        error: Option<String>,
        auto: bool,
    },
    FileOpsDone {
        moved: usize,
        errors: usize,
        error_samples: Vec<String>,
        tracks: Vec<Track>,
    },
    ConverterProgress {
        done: usize,
        total: usize,
    },
    ConverterDone {
        converted: usize,
        errors: usize,
        error_samples: Vec<String>,
    },
    LyricsFetched {
        track_id: TrackId,
        result: Result<Option<String>, String>,
    },
    DrAnalysisDone {
        title: String,
        summary: rb_audio::AlbumDrSummary,
    },
    RadioSearchDone(Result<Vec<RadioStation>, String>),
    CoverEmbedded {
        track_ids: Vec<TrackId>,
        errors: Vec<String>,
    },
    MbSearchDone(Result<Vec<MbReleaseCandidate>, String>),
    MbDetailDone(Result<(MbReleaseCandidate, Option<Vec<u8>>), String>),
    MbApplyDone {
        updated_tracks: Vec<Track>,
        linked_count: usize,
        link_only: bool,
        errors: Vec<String>,
    },
    AcoustIdDone {
        fingerprinted: usize,
        linked: usize,
        skipped: usize,
        errors: Vec<String>,
    },
    ImportPathsDone {
        target_playlist_idx: Option<usize>,
        tracks: Vec<Track>,
        added_ids: Vec<TrackId>,
        label: String,
        auto_play_first: bool,
    },
    ImportedPlaylistFile {
        name: String,
        tracks: Vec<Track>,
        track_ids: Vec<TrackId>,
        auto_play_first: bool,
    },
    AccentIconsReady {
        accent: [u8; 3],
        rgba_64: Vec<u8>,
        rgba_32: Vec<u8>,
    },
    AlbumTreeReady {
        gen_id: u64,
        nodes: Arc<Vec<LibraryTreeNode>>,
    },
    AlbumCardsReady {
        gen_id: u64,
        cards: Arc<Vec<AlbumCard>>,
    },
    InsightsReady {
        gen_id: u64,
        insights: Arc<ListeningInsights>,
    },
    FacetsReady {
        gen_id: u64,
        cols: Vec<Vec<(String, usize)>>,
        matching_ids: Option<HashSet<TrackId>>,
    },
    FileDialogPaths {
        target: FileDialogTarget,
        paths: Vec<PathBuf>,
    },
    AutoEqImported(Result<rb_audio::ParametricEqConfig, String>),
    CoverBytesPicked {
        tracks: Vec<Track>,
        img_bytes: Vec<u8>,
    },
    TagUpdatesDone {
        context_label: String,
        saved_tracks: Vec<Track>,
        errors: usize,
        error_samples: Vec<String>,
    },
    LocalLyricsLoaded {
        track_id: TrackId,
        lines: Vec<LyricLine>,
        is_synced: bool,
    },
    OutputDevicesLoaded(Vec<String>),
    IncrementalLibraryPathsDone {
        tracks: Vec<Track>,
    },
    LastfmAuthStarted {
        auth_url: String,
    },
    LastfmAuthCompleted {
        username: String,
        session_key: String,
    },
    LastfmAuthFailed(String),
    LastfmLoveDone {
        track_id: TrackId,
        loved: bool,
        label: String,
    },
    LastfmStatus {
        pending_count: usize,
        last_scrobbled: Option<String>,
        last_error: Option<String>,
        auth_invalid: bool,
    },
    Info(String),
    Warning(String),
    ScanError(String),
    TrackedJobError(String),
    Error(String),
}
