use crate::KassetteApp;
use crate::file_dialogs::open_dir_in_os;
use crate::jobs::{
    spawn_batch_fetch_artist_art, spawn_fetch_artist_art, spawn_save_artist_images,
};
use crate::library_catalog::resolve_track_artists;
use rb_core::Track;
use rb_library::artist_art::{ArtistArtIndex, normalize_artist_key};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::warn;

impl KassetteApp {
    pub(crate) fn effective_artist_art_folder(&self) -> PathBuf {
        self.appearance.effective_artist_art_folder(&self.db.path)
    }

    pub(crate) fn ensure_artist_art_folder_configured(&mut self) -> PathBuf {
        match self
            .appearance
            .ensure_artist_art_folder_configured(&self.db.path)
        {
            Ok(dir) => dir,
            Err(msg) => {
                warn!("{msg}");
                self.log(msg);
                self.effective_artist_art_folder()
            }
        }
    }

    pub(crate) fn save_artist_image_files(&mut self, artist: String, files: Vec<PathBuf>) {
        if artist.trim().is_empty() || files.is_empty() {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        spawn_save_artist_images(root, artist, files, self.bg_tx.clone());
    }

    pub(crate) fn trigger_fetch_artist_art(&mut self, artist: String, auto: bool) {
        if !self.artist_art.catalog.begin_fetch(&artist, auto) {
            return;
        }
        let root = self.ensure_artist_art_folder_configured();
        if !auto {
            self.log(format!("Looking up artist photo for '{artist}'..."));
        }
        spawn_fetch_artist_art(root, artist, auto, self.bg_tx.clone());
    }

    pub(crate) fn trigger_batch_fetch_missing_artist_art(&mut self, auto: bool) {
        self.artist_art.catalog.cancel_batch_fetch();
        let mut targets = collect_missing_artist_art_targets(
            &self.catalog.tracks,
            &self.artist_art.catalog.index,
            self.artist_art.catalog.pending_fetches(),
            auto.then(|| self.artist_art.catalog.auto_attempted_fetches()),
        );
        if targets.is_empty() {
            if !auto {
                self.log("All library artists already have photos.");
            }
            return;
        }
        if let Some(tid) = self.playback.playing_track_id
            && let Some(track) = self.get_track(tid)
        {
            let priority = resolve_track_artists(track);
            prioritize_artist_targets(&mut targets, &priority);
        }
        let count = targets.len();
        let root = self.ensure_artist_art_folder_configured();
        let (gen_id, cancel) = self.artist_art.catalog.start_batch_fetch(&targets, auto);
        self.log(format!(
            "Fetching missing artist photos for {count} artist(s) in background..."
        ));
        spawn_batch_fetch_artist_art(gen_id, root, targets, cancel, self.bg_tx.clone());
    }

    pub(crate) fn cancel_batch_fetch_artist_art(&mut self) {
        if self.artist_art.catalog.cancel_batch_fetch() {
            self.log("Stopping batch artist photo fetch...");
        }
    }

    pub(crate) fn open_artist_art_folder_in_os(&mut self) {
        let dir = self.ensure_artist_art_folder_configured();
        if let Err(e) = open_dir_in_os(&dir) {
            warn!("Failed to open artist art folder {}: {e}", dir.display());
            self.log(format!("Failed to open artist art folder: {e}"));
        }
    }
}

fn is_non_fetchable_artist(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed == "?"
        || trimmed.eq_ignore_ascii_case("[Unknown Artist]")
        || trimmed.eq_ignore_ascii_case("Various Artists")
        || trimmed.eq_ignore_ascii_case("Various")
}

pub(crate) fn collect_missing_artist_art_targets(
    tracks: &[Arc<Track>],
    index: &ArtistArtIndex,
    pending_fetches: &HashSet<String>,
    skip_attempted: Option<&HashSet<String>>,
) -> Vec<(String, Option<PathBuf>)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut targets = Vec::new();
    for t in tracks {
        if !t.in_library {
            continue;
        }
        let sample_path = (!t.is_stream()).then(|| t.path.clone());
        for artist in resolve_track_artists(t) {
            if is_non_fetchable_artist(&artist) {
                continue;
            }
            let key = normalize_artist_key(&artist);
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            if index.get(&artist).is_some() || pending_fetches.contains(&key) {
                continue;
            }
            if skip_attempted.is_some_and(|set| set.contains(&key)) {
                continue;
            }
            targets.push((artist, sample_path.clone()));
        }
    }
    targets
}

/// Promotes any targets matching `priority_artists` to the front of the batch queue,
/// preserving relative order within both the prioritized and remaining slices.
pub(crate) fn prioritize_artist_targets(
    targets: &mut Vec<(String, Option<PathBuf>)>,
    priority_artists: &[String],
) {
    if priority_artists.is_empty() || targets.len() <= 1 {
        return;
    }
    let priority_keys: HashSet<String> = priority_artists
        .iter()
        .map(|a| normalize_artist_key(a))
        .filter(|k| !k.is_empty())
        .collect();
    if priority_keys.is_empty() {
        return;
    }
    let mut front = Vec::new();
    let mut rest = Vec::with_capacity(targets.len());
    for entry in targets.drain(..) {
        if priority_keys.contains(&normalize_artist_key(&entry.0)) {
            front.push(entry);
        } else {
            rest.push(entry);
        }
    }
    front.extend(rest);
    *targets = front;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_missing_artist_targets_deduplicates_skips_indexed_and_placeholders() {
        let make = |id: i64, artist: &str| {
            let mut trk = crate::library_tree::tests::make_test_track(id, artist, "Alb");
            trk.path = PathBuf::from(format!("/music/{id}.flac"));
            trk
        };
        let mut t1 = make(1, "");
        t1.tags.set_multi("ARTIST", "Method One; ASC");
        let t2 = make(2, "Various Artists");
        let t3 = make(3, "Daft Punk");
        let mut t4 = make(4, "asc");
        t4.in_library = false;

        let mut idx = ArtistArtIndex::default();
        idx.upsert_saved_image("Daft Punk", PathBuf::from("/art/Daft Punk/artist.jpg"));

        let mut attempted = HashSet::new();
        attempted.insert(normalize_artist_key("Method One"));

        let tracks = vec![Arc::new(t1), Arc::new(t2), Arc::new(t3), Arc::new(t4)];
        let pending = HashSet::new();

        let auto_targets =
            collect_missing_artist_art_targets(&tracks, &idx, &pending, Some(&attempted));
        let auto_names: Vec<&str> = auto_targets.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(auto_names, vec!["ASC"]);

        let manual_targets = collect_missing_artist_art_targets(&tracks, &idx, &pending, None);
        let manual_names: Vec<&str> = manual_targets.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(manual_names, vec!["Method One", "ASC"]);

        let mut prioritized = manual_targets;
        prioritize_artist_targets(&mut prioritized, &["asc".to_string()]);
        let prioritized_names: Vec<&str> = prioritized.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(prioritized_names, vec!["ASC", "Method One"]);
    }
}

