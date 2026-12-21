use crate::db::upsert_track_tx;
use crate::{LibraryDb, LibraryError, ScanStats, cue, now_unix_secs};
use lofty::file::AudioFile;
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use rayon::prelude::*;
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::UNIX_EPOCH;
use tracing::{info, warn};

const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "ogg", "oga", "m4a", "mp4", "aac", "alac", "wav", "aiff", "aif", "caf", "mkv",
    "mka", "webm", "wv", "ape", "opus",
];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|&a| ext.eq_ignore_ascii_case(a)))
}

pub fn is_fs_remove_or_rename(event: &Event) -> bool {
    event.kind.is_remove()
        || matches!(
            event.kind,
            notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
        )
}

impl LibraryDb {
    /// Scans the given library root directories in parallel with `rayon` and upserts changed tracks as `in_library = true`.
    pub fn scan_directories(&mut self, roots: &[PathBuf]) -> Result<ScanStats, LibraryError> {
        self.scan_paths_with_flag(roots, true, false).map(|(s, _)| s)
    }

    fn scan_paths_with_flag(
        &mut self,
        roots: &[PathBuf],
        in_library: bool,
        collect_ids: bool,
    ) -> Result<(ScanStats, Vec<TrackId>), LibraryError> {
        let mut audio_files = Vec::new();
        let mut cue_files = Vec::new();

        for root in roots {
            collect_files(root, &mut audio_files, &mut cue_files);
        }

        let mut stats = ScanStats {
            files_seen: audio_files.len(),
            ..Default::default()
        };

        // Parse CUE sheets first so we know which companion audio files are CUE-backed (avoiding duplicate album entries).
        let mut all_cue_tracks: Vec<Track> = Vec::new();
        let mut cue_backed_paths: HashSet<PathBuf> = HashSet::new();
        for cue_path in &cue_files {
            match cue::parse_cue_file(cue_path) {
                Ok(cue_tracks) => {
                    for ct in cue_tracks {
                        if ct.path.is_file() {
                            cue_backed_paths.insert(ct.path.clone());
                            all_cue_tracks.push(ct);
                        }
                    }
                }
                Err(e) => {
                    warn!("Failed to parse CUE sheet '{}': {e}", cue_path.display());
                    stats.errors += 1;
                }
            }
        }

        // Load existing (path, subsong=0) -> (id, file_size, modified_unix) to skip unchanged files.
        // When scanning library roots (`in_library == true`), only skip entries already marked `in_library = 1`
        // so previously ad-hoc playlist tracks under a newly added root get promoted cleanly.
        let mut existing: HashMap<String, (i64, u64, i64)> = HashMap::new();
        if audio_files.len() <= 64 {
            let sql = if in_library {
                "SELECT id, file_size, modified_unix FROM tracks WHERE path = ?1 AND subsong_index = 0 AND in_library = 1"
            } else {
                "SELECT id, file_size, modified_unix FROM tracks WHERE path = ?1 AND subsong_index = 0"
            };
            let mut stmt = self.conn.prepare_cached(sql)?;
            for p in &audio_files {
                let key = p.to_string_lossy();
                let mut rows = stmt.query_map(params![key.as_ref()], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)? as u64,
                        row.get::<_, i64>(2)?,
                    ))
                })?;
                if let Some(res) = rows.next() {
                    let (id, sz, mtime) = res?;
                    existing.insert(key.into_owned(), (id, sz, mtime));
                }
            }
        } else {
            let sql = if in_library {
                "SELECT id, path, file_size, modified_unix FROM tracks WHERE subsong_index = 0 AND in_library = 1"
            } else {
                "SELECT id, path, file_size, modified_unix FROM tracks WHERE subsong_index = 0"
            };
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? as u64,
                    row.get::<_, i64>(3)?,
                ))
            })?;
            for r in rows {
                let (id, p, sz, mtime) = r?;
                existing.insert(p, (id, sz, mtime));
            }
        }

        enum ScanItem {
            Skipped(Option<(String, i64, TrackId)>),
            Parsed(Result<Track, String>),
        }

        let scan_items: Vec<ScanItem> = audio_files
            .par_iter()
            .map(|p| {
                if cue_backed_paths.contains(p) {
                    return ScanItem::Skipped(None);
                }
                let key = p.to_string_lossy();
                if let Ok(meta) = std::fs::metadata(p) {
                    let sz = meta.len();
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    if let Some(&(existing_id, ex_sz, ex_mtime)) = existing.get(key.as_ref())
                        && (ex_sz, ex_mtime) == (sz, mtime)
                    {
                        return ScanItem::Skipped(
                            collect_ids.then(|| (key.into_owned(), 0, TrackId(existing_id))),
                        );
                    }
                }
                ScanItem::Parsed(read_track_metadata(p).map_err(|e| format!("{}: {e}", p.display())))
            })
            .collect();

        let cue_audio_props: HashMap<PathBuf, AudioProperties> = cue_backed_paths
            .par_iter()
            .filter_map(|p| match read_track_metadata(p) {
                Ok(t) => Some((p.clone(), t.audio)),
                Err(e) => {
                    warn!("Failed to read CUE audio properties '{}': {e}", p.display());
                    None
                }
            })
            .collect();

        let mut matched: Vec<(String, i64, TrackId)> = if collect_ids {
            Vec::with_capacity(scan_items.len() + all_cue_tracks.len())
        } else {
            Vec::new()
        };

        let tx = self.conn.transaction()?;
        for item in scan_items {
            match item {
                ScanItem::Skipped(entry) => {
                    stats.tracks_skipped += 1;
                    if let Some(m) = entry {
                        matched.push(m);
                    }
                }
                ScanItem::Parsed(Ok(mut track)) => {
                    track.in_library = in_library;
                    let tid = upsert_track_tx(&tx, &track)?;
                    if collect_ids {
                        matched.push((track.path.to_string_lossy().into_owned(), 0, tid));
                    }
                    stats.tracks_updated += 1;
                }
                ScanItem::Parsed(Err(e)) => {
                    warn!("Failed to parse audio metadata: {e}");
                    stats.errors += 1;
                }
            }
        }

        // Remove any raw subsong_index=0 entries now superseded by CUE sheets, then upsert CUE sub-tracks.
        for path in &cue_backed_paths {
            tx.execute(
                "DELETE FROM tracks WHERE path = ?1 AND subsong_index = 0",
                params![path.to_string_lossy().as_ref()],
            )?;
        }
        for mut ct in all_cue_tracks {
            ct.in_library = in_library;
            if let Some(audio) = cue_audio_props.get(&ct.path) {
                ct.audio = audio.clone();
            }
            let sub_idx = ct.subsong_index.unwrap_or(0) as i64;
            let tid = upsert_track_tx(&tx, &ct)?;
            if collect_ids {
                matched.push((ct.path.to_string_lossy().into_owned(), sub_idx, tid));
            }
            stats.cue_tracks_added += 1;
        }

        tx.commit()?;
        info!(
            "Scan complete: seen={}, updated={}, skipped={}, cue={}, errors={}",
            stats.files_seen,
            stats.tracks_updated,
            stats.tracks_skipped,
            stats.cue_tracks_added,
            stats.errors
        );

        if !collect_ids {
            return Ok((stats, Vec::new()));
        }

        matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen_ids = HashSet::with_capacity(matched.len());
        let ids: Vec<TrackId> = matched
            .into_iter()
            .filter_map(|(_, _, id)| seen_ids.insert(id).then_some(id))
            .collect();
        Ok((stats, ids))
    }

    /// Scans ad-hoc dropped files/folders/CUE sheets (`in_library = false`) and returns matching TrackIds.
    pub fn scan_paths_collecting_ids(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Vec<TrackId>, LibraryError> {
        self.scan_paths_with_flag(paths, false, true).map(|(_, ids)| ids)
    }

    /// Incrementally scans changed paths inside configured library roots (`in_library = true`) and returns their TrackIds.
    pub fn scan_library_paths_collecting_ids(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Vec<TrackId>, LibraryError> {
        self.scan_paths_with_flag(paths, true, true).map(|(_, ids)| ids)
    }
}

fn collect_files(dir: &Path, audio: &mut Vec<PathBuf>, cues: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry
                .file_type()
                .map(|ft| ft.is_dir())
                .unwrap_or_else(|_| path.is_dir());
            if is_dir {
                collect_files(&path, audio, cues);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
            {
                cues.push(path);
            } else if is_audio_file(&path) {
                audio.push(path);
            }
        }
        return;
    }
    if dir.is_file() {
        if dir
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
        {
            cues.push(dir.to_path_buf());
        } else if is_audio_file(dir) {
            audio.push(dir.to_path_buf());
        }
    }
}

/// Reads metadata and audio stream properties from a file using `lofty`.
pub fn read_track_metadata(path: &Path) -> Result<Track, Box<dyn std::error::Error + Send + Sync>> {
    let meta = std::fs::metadata(path)?;
    let file_size = meta.len();
    let modified_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Skip reading embedded cover art during library/folder scanning so multi-MB artwork
    // payloads aren't allocated and immediately discarded for every track.
    let tagged_file = lofty::probe::Probe::open(path)?
        .options(lofty::config::ParseOptions::new().read_cover_art(false))
        .read()?;
    let props = tagged_file.properties();
    let codec = format!("{:?}", tagged_file.file_type()).to_uppercase();

    let mut tags = TagMap::new();
    let mut rg = ReplayGainInfo::default();

    if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
        for item in tag.items() {
            if let Some(val) = item.value().text() {
                let key_owned: String;
                let key_str = match item.key() {
                    ItemKey::TrackTitle => "TITLE",
                    ItemKey::TrackArtist => "ARTIST",
                    ItemKey::AlbumTitle => "ALBUM",
                    ItemKey::AlbumArtist => "ALBUM ARTIST",
                    ItemKey::Genre => "GENRE",
                    ItemKey::RecordingDate | ItemKey::Year => "DATE",
                    ItemKey::TrackNumber => "TRACKNUMBER",
                    ItemKey::DiscNumber => "DISCNUMBER",
                    ItemKey::ReplayGainTrackGain => {
                        rg.track_gain_db = parse_rg_db(val);
                        "REPLAYGAIN_TRACK_GAIN"
                    }
                    ItemKey::ReplayGainTrackPeak => {
                        rg.track_peak = val.trim().parse::<f32>().ok();
                        "REPLAYGAIN_TRACK_PEAK"
                    }
                    ItemKey::ReplayGainAlbumGain => {
                        rg.album_gain_db = parse_rg_db(val);
                        "REPLAYGAIN_ALBUM_GAIN"
                    }
                    ItemKey::ReplayGainAlbumPeak => {
                        rg.album_peak = val.trim().parse::<f32>().ok();
                        "REPLAYGAIN_ALBUM_PEAK"
                    }
                    ItemKey::Composer => "COMPOSER",
                    ItemKey::Comment => "COMMENT",
                    ItemKey::Label => "PUBLISHER",
                    ItemKey::Conductor => "CONDUCTOR",
                    ItemKey::Lyrics | ItemKey::UnsyncLyrics => "LYRICS",
                    other => {
                        if let Some(mapped) = other.map_key(lofty::tag::TagType::VorbisComments) {
                            key_owned = mapped.to_ascii_uppercase();
                        } else {
                            key_owned = format!("{other:?}").to_ascii_uppercase();
                        }
                        key_owned.as_str()
                    }
                };
                tags.add_multi(key_str, val);
            }
        }

        if tags.get_all("TITLE").is_empty()
            && let Some(v) = tag.title()
        {
            tags.add("TITLE", v.as_ref());
        }
        if tags.get_all("ARTIST").is_empty()
            && let Some(v) = tag.artist()
        {
            tags.add_multi("ARTIST", v.as_ref());
        }
        if tags.get_all("ALBUM").is_empty()
            && let Some(v) = tag.album()
        {
            tags.add("ALBUM", v.as_ref());
        }
        if tags.get_all("GENRE").is_empty()
            && let Some(v) = tag.genre()
        {
            tags.add_multi("GENRE", v.as_ref());
        }
        if tags.get_all("DATE").is_empty()
            && let Some(y) = tag.date()
        {
            tags.add("DATE", y.year.to_string());
        }
        if tags.get_all("TRACKNUMBER").is_empty()
            && let Some(t) = tag.track()
        {
            tags.add("TRACKNUMBER", t.to_string());
        }
        if tags.get_all("DISCNUMBER").is_empty()
            && let Some(d) = tag.disk()
        {
            tags.add("DISCNUMBER", d.to_string());
        }
        if tags.get_all("ALBUM ARTIST").is_empty()
            && let Some(aa) = tag.get_string(ItemKey::AlbumArtist)
        {
            tags.add_multi("ALBUM ARTIST", aa);
        }
    }

    Ok(Track {
        id: TrackId(0),
        path: path.to_path_buf(),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size,
        modified_unix_secs,
        added_unix_secs: now_unix_secs(),
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: props.sample_rate().unwrap_or(0),
            channels: props.channels().unwrap_or(0) as u16,
            bit_depth: props.bit_depth(),
            bitrate_kbps: props.audio_bitrate(),
            duration_ms: props.duration().as_millis() as u64,
            codec,
        },
        replay_gain: rg,
        tags,
        rating: None,
        play_count: 0,
        in_library: false,
    })
}

fn parse_rg_db(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.trim().parse::<f32>().ok()
}

/// Live filesystem watcher for configured library roots.
pub struct LibraryWatcher {
    _watcher: RecommendedWatcher,
    pub events: mpsc::Receiver<Result<Event, notify::Error>>,
}

impl LibraryWatcher {
    pub fn watch(roots: &[PathBuf]) -> Result<Self, LibraryError> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res| {
            if tx.send(res).is_err() {
                tracing::debug!("LibraryWatcher event receiver closed");
            }
        })?;
        for root in roots {
            if root.exists()
                && let Err(e) = watcher.watch(root, RecursiveMode::Recursive)
            {
                warn!("Failed to watch {}: {e}", root.display());
            }
        }
        Ok(Self {
            _watcher: watcher,
            events: rx,
        })
    }
}

