use crate::RustbarApp;
use crate::jobs::{
    spawn_album_rg_scan, spawn_cover_embed, spawn_dr_analysis, spawn_lyrics_fetch,
    spawn_radio_search, spawn_track_rg_scan,
};
use crate::modals::PrefTab;
use crate::panes::PaneKind;
use crate::state::TagEditDraft;
use rb_core::{Track, TrackId};

#[derive(Default)]
pub(crate) struct ToolActions {
    pub(crate) open_prefs_tab: Option<PrefTab>,
    pub(crate) scan_album_rg_tracks: Option<Vec<Track>>,
    pub(crate) scan_rg_tracks: Vec<Track>,
    pub(crate) analyze_dr_tracks: Option<(String, Vec<Track>)>,
    pub(crate) discard_tags: bool,
    pub(crate) set_rating: Option<(Vec<TrackId>, Option<u8>)>,
    pub(crate) save_tags: Option<TagEditDraft>,
    pub(crate) open_file_ops: Option<Vec<Track>>,
    pub(crate) open_converter: Option<Vec<Track>>,
    pub(crate) open_properties: Option<Option<Vec<usize>>>,
    pub(crate) open_musicbrainz: Option<Vec<Track>>,
    pub(crate) embed_cover: Option<(Vec<Track>, Vec<u8>)>,
    pub(crate) open_abx: Option<(Track, Track)>,
    pub(crate) fetch_lyrics: Option<TrackId>,
    pub(crate) search_radio: Option<(String, String)>,
    pub(crate) close_pane: Option<PaneKind>,
}

impl ToolActions {
    pub(crate) fn apply(self, app: &mut RustbarApp) {
        if let Some(tab) = self.open_prefs_tab {
            app.prefs_state.tab = tab;
            app.prefs_state.open = true;
        }
        if let Some(album_tracks) = self.scan_album_rg_tracks {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Scanning Album ReplayGain for {} track(s)...",
                album_tracks.len()
            ));
            spawn_album_rg_scan(album_tracks, app.bg_tx.clone());
        }
        for track in self.scan_rg_tracks {
            app.active_bg_jobs += 1;
            app.log(format!("Scanning ReplayGain for {}...", track.path.display()));
            spawn_track_rg_scan(track, app.bg_tx.clone());
        }
        if let Some((dr_title, dr_tracks)) = self.analyze_dr_tracks {
            app.active_bg_jobs += 1;
            app.log(format!(
                "Analyzing Dynamic Range for {} track(s)...",
                dr_tracks.len()
            ));
            spawn_dr_analysis(dr_title, dr_tracks, app.bg_tx.clone());
        }
        if self.discard_tags {
            app.tag_draft = None;
        }
        if let Some((ids, rating)) = self.set_rating {
            app.set_tracks_rating(&ids, rating);
        }
        if let Some(draft) = self.save_tags {
            let updated: Vec<Track> = draft
                .track_ids
                .iter()
                .filter_map(|tid| {
                    let &idx = app.track_index.get(tid)?;
                    let mut t = (*app.tracks[idx]).clone();
                    draft.apply_to_tag_map(&mut t.tags);
                    Some(t)
                })
                .collect();
            if let Some(ref mut d) = app.tag_draft {
                d.dirty = false;
            }
            app.persist_tag_updates(updated, "Tag Editor");
        }
        if let Some(tracks) = self.open_file_ops {
            app.file_ops_dlg.tracks = tracks;
            app.file_ops_dlg.open = true;
        }
        if let Some(tracks) = self.open_converter {
            app.converter_dlg.tracks = tracks;
            app.converter_dlg.open = true;
        }
        if let Some(rows_opt) = self.open_properties {
            app.open_properties_modal(rows_opt);
        }
        if let Some(tracks) = self.open_musicbrainz
            && !tracks.is_empty()
        {
            let first = &tracks[0];
            app.musicbrainz_dlg.artist_query = first
                .tags
                .get_first("ALBUM ARTIST")
                .or_else(|| first.tags.get_first("ARTIST"))
                .unwrap_or("")
                .to_string();
            app.musicbrainz_dlg.album_query =
                first.tags.get_first("ALBUM").unwrap_or("").to_string();
            app.musicbrainz_dlg.tracks = tracks;
            app.musicbrainz_dlg.candidates.clear();
            app.musicbrainz_dlg.selected_mbid = None;
            app.musicbrainz_dlg.detail = None;
            app.musicbrainz_dlg.error = None;
            app.musicbrainz_dlg.open = true;
        }
        if let Some((tracks, img_bytes)) = self.embed_cover
            && !tracks.is_empty()
        {
            app.active_bg_jobs += 1;
            app.log(format!("Embedding cover art into {} file(s)...", tracks.len()));
            spawn_cover_embed(tracks, img_bytes, app.bg_tx.clone());
        }
        if let Some((a, b)) = self.open_abx {
            app.abx_state.open_with_tracks(a, b);
        }
        if let Some(tid) = self.fetch_lyrics
            && app.lyrics.fetching != Some(tid)
            && let Some(t) = app.get_track(tid).cloned()
        {
            app.lyrics.fetching = Some(tid);
            app.lyrics.fetch_status = None;
            app.active_bg_jobs += 1;
            let artist = rb_titlefmt::resolve_field("artist", &t).text;
            let title = rb_titlefmt::resolve_field("title", &t).text;
            app.log(format!("Looking up lyrics on LRCLIB for {artist} — {title}..."));
            spawn_lyrics_fetch(tid, t, app.bg_tx.clone());
        }
        if let Some((query, tag)) = self.search_radio
            && !app.radio.searching
        {
            app.radio.searching = true;
            app.radio.error = None;
            app.active_bg_jobs += 1;
            spawn_radio_search(query, tag, app.bg_tx.clone());
        }
        if let Some(kind) = self.close_pane {
            app.close_pane_kind(kind);
        }
    }
}

