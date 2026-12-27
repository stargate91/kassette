use crate::album_cards::{AlbumCard, ArtistCard};
use crate::artist_art::ArtistImageKey;
use crate::artwork_cache::ArtworkKey;
use crate::file_dialogs::FileDialogTarget;
use crate::library_tree::LibraryTreeNode;
use egui::ColorImage;
use rb_core::{Track, TrackId};
use rb_library::ScanStats;
use rb_library::artist_art::{ArtistArtBundle, ArtistArtIndex};
use rb_library::cover_art::PictureSlot;
use rb_services::insights::ListeningInsights;
use rb_services::discogs::{DiscogsReleaseDetail, DiscogsReleaseSummary};
use rb_services::lyrics::LyricLine;
use rb_services::musicbrainz::MbReleaseCandidate;
use rb_services::radio::RadioStation;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) enum LibraryJobMsg {
    ScanDone {
        stats: ScanStats,
        tracks: Vec<Track>,
    },
    IncrementalLibraryPathsDone {
        tracks: Vec<Track>,
    },
    ImportPathsDone {
        target_playlist_idx: Option<usize>,
        insert_at: Option<usize>,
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
    ScanError(String),
}

pub(crate) enum ArtworkJobMsg {
    ThumbDone {
        key: Arc<ArtworkKey>,
        image: Option<ColorImage>,
        dominant_rgb: Option<[u8; 3]>,
    },
    FullDone {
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
    CompanionArtLoaded {
        album_dir: PathBuf,
        bundle: ArtistArtBundle,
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
    ArtistArtBatchProgress {
        gen_id: u64,
        artist: String,
        saved_path: Option<PathBuf>,
        done: usize,
        total: usize,
    },
    ArtistArtBatchDone {
        gen_id: u64,
        done: usize,
        saved: usize,
        cancelled: bool,
    },
    AccentIconsReady {
        accent: [u8; 3],
        rgba_64: Vec<u8>,
        rgba_32: Vec<u8>,
    },
    CoverBytesPicked {
        tracks: Vec<Track>,
        slot: PictureSlot,
        img_bytes: Vec<u8>,
    },
    CoverEmbedded {
        track_ids: Vec<TrackId>,
        slot: PictureSlot,
        errors: Vec<String>,
    },
    PictureSlotRemoved {
        track_ids: Vec<TrackId>,
        slot: PictureSlot,
        removed_count: usize,
        errors: Vec<String>,
    },
    PropertiesArtworkLoaded {
        gen_id: u64,
        slots: Vec<LoadedSlotEntry>,
    },
}

#[derive(Clone)]
pub(crate) enum LoadedSlotStatus {
    Absent,
    Multiple {
        file_count: usize,
    },
    Present {
        thumbnail: ColorImage,
        width: u32,
        height: u32,
        byte_len: usize,
        format_label: String,
        is_embedded: bool,
    },
}

#[derive(Clone)]
pub(crate) struct LoadedSlotEntry {
    pub(crate) slot: PictureSlot,
    pub(crate) status: LoadedSlotStatus,
}

pub(crate) enum TaggingJobMsg {
    ReplayGain {
        track: Track,
    },
    AlbumReplayGain {
        tracks: Vec<Track>,
    },
    FileOps {
        moved: usize,
        errors: usize,
        error_samples: Vec<String>,
        tracks: Vec<Track>,
    },
    TagUpdates {
        context_label: String,
        saved_tracks: Vec<Track>,
        errors: usize,
        error_samples: Vec<String>,
    },
    PropertiesTagsLoaded {
        gen_id: u64,
        refreshed: Vec<(TrackId, rb_core::TagMap)>,
    },
    MbSearch(Result<Vec<MbReleaseCandidate>, String>),
    MbDetail(Result<(MbReleaseCandidate, Option<Vec<u8>>), String>),
    MbApply {
        updated_tracks: Vec<Track>,
        linked_count: usize,
        errors: Vec<String>,
    },
    AcoustId {
        updated_tracks: Vec<Track>,
        fingerprinted: usize,
        tagged: usize,
        skipped: usize,
        errors: Vec<String>,
    },
    BpmScanDone {
        tracks: Vec<Track>,
        errors: Vec<String>,
    },
    DiscogsSearch(Result<Vec<DiscogsReleaseSummary>, String>),
    DiscogsDetail(Result<(DiscogsReleaseDetail, Option<Vec<u8>>), String>),
    DiscogsApply {
        updated_tracks: Vec<Track>,
        errors: Vec<String>,
    },
}

pub(crate) use crate::jobs::presence::PresenceJobMsg;

pub(crate) enum AudioToolsJobMsg {
    WaveformDone {
        track_id: TrackId,
        peaks: Vec<f32>,
    },
    WaveformFailed {
        track_id: TrackId,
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
    DrAnalysisDone {
        title: String,
        summary: rb_audio::AlbumDrSummary,
    },
    VerifyDone {
        title: String,
        summary: rb_audio::VerifySummary,
    },
    BitCompareDone(rb_audio::BitCompareResult),
    SpectrogramDone(rb_audio::SpectrogramData),
    AutoEqImported(Result<rb_audio::ParametricEqConfig, String>),
    OutputDevicesLoaded(Vec<String>),
}

pub(crate) enum UiCacheJobMsg {
    AlbumTree {
        gen_id: u64,
        nodes: Arc<Vec<LibraryTreeNode>>,
    },
    AlbumCards {
        gen_id: u64,
        cards: Arc<Vec<AlbumCard>>,
        track_artists: Arc<Vec<ArtistCard>>,
    },
    Insights {
        gen_id: u64,
        insights: Arc<ListeningInsights>,
    },
    InsightsFailed {
        gen_id: u64,
        error: String,
    },
    Facets {
        gen_id: u64,
        cols: Vec<Vec<(String, usize)>>,
        matching_ids: Option<HashSet<TrackId>>,
    },
}

pub(crate) enum LastfmJobMsg {
    AuthStarted {
        auth_url: String,
    },
    AuthCompleted {
        username: String,
        session_key: String,
    },
    AuthFailed(String),
    LoveDone {
        track_id: TrackId,
        loved: bool,
        label: String,
    },
    Status {
        pending_count: usize,
        last_scrobbled: Option<String>,
        last_error: Option<String>,
        auth_invalid: bool,
    },
}

pub(crate) enum MediaJobMsg {
    LyricsFetched {
        track_id: TrackId,
        result: Result<Option<String>, String>,
    },
    LocalLyricsLoaded {
        track_id: TrackId,
        lines: Vec<LyricLine>,
        is_synced: bool,
    },
    RadioSearchDone(Result<Vec<RadioStation>, String>),
    ToolsInstallProgress(String),
    ToolsInstallDone(Result<Vec<String>, String>),
}

pub(crate) enum YtdlpJobMsg {
    MetadataLoaded {
        url: String,
        result: Result<Vec<rb_services::ytdlp::YtdlpTrackEntry>, String>,
        thumbnails: Vec<Option<(ColorImage, Option<[u8; 3]>)>>,
        action: crate::modals::OpenLocationAction,
        download_dir: Option<PathBuf>,
        target_playlist_idx: Option<Option<usize>>,
        insert_at: Option<usize>,
    },
    StreamsResolved {
        track_id: TrackId,
        gen_id: u64,
        url: String,
        result: Result<rb_services::ytdlp::YtdlpResolvedStreams, String>,
    },
    ClipCached {
        video_id: String,
        result: Result<Option<PathBuf>, String>,
    },
    ClipsSaved {
        saved_tracks: Vec<Track>,
        errors: Vec<String>,
        play_track_id: Option<(TrackId, u64)>,
    },
}

pub(crate) enum BgJobMsg {
    Library(LibraryJobMsg),
    Artwork(ArtworkJobMsg),
    Tagging(TaggingJobMsg),
    AudioTools(AudioToolsJobMsg),
    UiCache(UiCacheJobMsg),
    Lastfm(LastfmJobMsg),
    Presence(PresenceJobMsg),
    Media(MediaJobMsg),
    Ytdlp(YtdlpJobMsg),
    FileDialogPaths {
        target: FileDialogTarget,
        paths: Vec<PathBuf>,
    },
    Info(String),
    Warning(String),
    TrackedJobError(String),
    Error(String),
}

impl From<LibraryJobMsg> for BgJobMsg {
    fn from(v: LibraryJobMsg) -> Self {
        Self::Library(v)
    }
}
impl From<ArtworkJobMsg> for BgJobMsg {
    fn from(v: ArtworkJobMsg) -> Self {
        Self::Artwork(v)
    }
}
impl From<TaggingJobMsg> for BgJobMsg {
    fn from(v: TaggingJobMsg) -> Self {
        Self::Tagging(v)
    }
}
impl From<AudioToolsJobMsg> for BgJobMsg {
    fn from(v: AudioToolsJobMsg) -> Self {
        Self::AudioTools(v)
    }
}
impl From<UiCacheJobMsg> for BgJobMsg {
    fn from(v: UiCacheJobMsg) -> Self {
        Self::UiCache(v)
    }
}
impl From<LastfmJobMsg> for BgJobMsg {
    fn from(v: LastfmJobMsg) -> Self {
        Self::Lastfm(v)
    }
}
impl From<MediaJobMsg> for BgJobMsg {
    fn from(v: MediaJobMsg) -> Self {
        Self::Media(v)
    }
}
impl From<YtdlpJobMsg> for BgJobMsg {
    fn from(v: YtdlpJobMsg) -> Self {
        Self::Ytdlp(v)
    }
}
impl From<PresenceJobMsg> for BgJobMsg {
    fn from(v: PresenceJobMsg) -> Self {
        Self::Presence(v)
    }
}

