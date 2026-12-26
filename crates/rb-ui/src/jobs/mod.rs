mod album_art;
mod artist_art;
mod audio;
mod backdrop;
mod db_writer;
mod handlers;
mod identification;
mod library;
mod lyrics;
mod messages;
mod presence;
mod progress;
mod radio;
mod runtime;
mod scrobble;
mod tagging;
mod tools;
mod ui_cache;
pub(crate) mod video;
mod ytdlp;

pub(crate) use album_art::{ArtworkRequest, ArtworkSender, spawn_artwork_workers};
pub(crate) use artist_art::{
    ArtistImageRequest, ArtistImageSender, spawn_artist_image_workers,
    spawn_batch_fetch_artist_art, spawn_fetch_artist_art, spawn_save_artist_images,
    spawn_scan_artist_art_folder,
};
pub(crate) use audio::{
    spawn_album_rg_scan, spawn_bit_compare, spawn_bpm_scan, spawn_converter, spawn_dr_analysis,
    spawn_list_output_devices, spawn_load_waveform, spawn_spectrogram, spawn_track_rg_scan,
    spawn_verify_tracks,
};
pub(crate) use backdrop::{BackdropSource, spawn_load_backdrop};
pub(crate) use db_writer::{DbWriteMsg, DbWriter, spawn_db_writer};
pub(crate) use identification::{
    spawn_acoustid_identify, spawn_discogs_apply, spawn_discogs_detail, spawn_discogs_search,
    spawn_mb_apply, spawn_mb_detail, spawn_mb_search,
};
pub(crate) use library::{
    spawn_directory_scan, spawn_import_paths, spawn_incremental_library_scan,
};
pub(crate) use lyrics::{spawn_load_local_lyrics, spawn_lyrics_fetch};
pub(crate) use messages::{
    ArtworkJobMsg, AudioToolsJobMsg, BgJobMsg, LastfmJobMsg, LibraryJobMsg, MediaJobMsg,
    TaggingJobMsg, UiCacheJobMsg, YtdlpJobMsg,
};
pub(crate) use presence::{
    DiscordCmd, LbCmd, LbUiStatus, send_discord_cmd, send_lb_cmd, send_lb_transition,
    spawn_discord_worker, spawn_listenbrainz_worker,
};
pub(crate) use progress::TaskProgressTracker;
pub(crate) use radio::spawn_radio_search;
pub(crate) use runtime::send_bg;
pub(crate) use scrobble::{
    ScrobbleCmd, send_scrobble_cmd, send_scrobble_transition, spawn_scrobble_worker,
};
pub(crate) use tagging::{
    spawn_cover_embed, spawn_file_ops, spawn_load_properties_artwork, spawn_load_properties_tags,
    spawn_remove_picture_slot, spawn_tag_updates,
};
pub(crate) use tools::spawn_install_external_tools;
pub(crate) use ui_cache::{
    spawn_build_accent_icons, spawn_rebuild_album_cards, spawn_rebuild_album_tree,
    spawn_rebuild_facets, spawn_rebuild_insights,
};
pub(crate) use ytdlp::{
    spawn_save_youtube_clips, spawn_ytdlp_cache_clip, spawn_ytdlp_metadata,
    spawn_ytdlp_resolve_streams,
};
