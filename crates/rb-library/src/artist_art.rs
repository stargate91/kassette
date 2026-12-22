use rb_core::Track;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtistArtBundle {
    pub portraits: Vec<PathBuf>,
    pub backdrops: Vec<PathBuf>,
}

impl ArtistArtBundle {
    pub fn is_empty(&self) -> bool {
        self.portraits.is_empty() && self.backdrops.is_empty()
    }

    pub fn primary_portrait(&self) -> Option<&Path> {
        self.portraits
            .first()
            .or_else(|| self.backdrops.first())
            .map(PathBuf::as_path)
    }

    pub fn backdrop_paths(&self) -> &[PathBuf] {
        if self.backdrops.is_empty() {
            &self.portraits
        } else {
            &self.backdrops
        }
    }

    pub fn merge_from(&mut self, other: Self) {
        push_unique(&mut self.portraits, other.portraits);
        push_unique(&mut self.backdrops, other.backdrops);
    }
}

fn push_unique(dst: &mut Vec<PathBuf>, items: Vec<PathBuf>) {
    let mut seen: HashSet<PathBuf> = dst.iter().cloned().collect();
    for p in items {
        if seen.insert(p.clone()) {
            dst.push(p);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ArtistArtIndex {
    entries: HashMap<String, ArtistArtBundle>,
}

impl ArtistArtIndex {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, artist: &str) -> Option<&ArtistArtBundle> {
        let key = normalize_artist_key(artist);
        if key.is_empty() {
            return None;
        }
        self.entries.get(&key)
    }

    /// Scans `root` (top-level `<Artist>.<ext>` files and `<Artist>/` subfolders) into an in-memory index.
    pub fn build(root: &Path) -> Self {
        let mut entries: HashMap<String, ArtistArtBundle> = HashMap::new();
        let Ok(read_dir) = std::fs::read_dir(root) else {
            return Self::default();
        };

        let mut children: Vec<PathBuf> = read_dir.filter_map(|e| e.ok().map(|x| x.path())).collect();
        children.sort();

        for path in children {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if path.is_file() {
                if !is_supported_image(&path) {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let key = normalize_artist_key(stem);
                if key.is_empty() {
                    continue;
                }
                entries.entry(key).or_default().portraits.push(path);
            } else if path.is_dir() {
                let key = normalize_artist_key(name);
                if key.is_empty() {
                    continue;
                }
                let bundle = scan_artist_subfolder(&path);
                if !bundle.is_empty() {
                    entries.entry(key).or_default().merge_from(bundle);
                }
            }
        }

        Self { entries }
    }
}

fn scan_artist_subfolder(dir: &Path) -> ArtistArtBundle {
    let mut bundle = ArtistArtBundle::default();
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return bundle;
    };
    let mut files: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_file() && is_supported_image(p))
        .collect();
    files.sort();

    for path in files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem == "artist"
            || stem == "folder"
            || stem == "portrait"
            || stem == "thumb"
            || stem == "cover"
        {
            bundle.portraits.push(path);
        } else {
            bundle.backdrops.push(path);
        }
    }
    bundle
}

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| IMAGE_EXTS.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
}

/// Collapses filesystem punctuation and runs of whitespace so `"AC/DC"`, `"AC_DC"`, and `"AC-DC"`
/// normalize to the same lookup key while preserving Unicode letters and digits.
pub fn normalize_artist_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_space = true;
    for ch in name.trim().chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Extracts the primary artist name for artwork lookup (honoring the `"; "` multi-artist separator).
pub fn primary_artist_for_art(track: &Track) -> Option<String> {
    let raw = track
        .tags
        .get_first("ARTIST")
        .or_else(|| track.tags.get_first("ALBUM ARTIST"))?
        .trim();
    let first = raw.split("; ").next().unwrap_or(raw).trim();
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

/// Discovers artist portrait and fanart files located alongside the album or its parent artist directory.
pub fn discover_companion_artist_art(track_path: &Path) -> ArtistArtBundle {
    let mut bundle = ArtistArtBundle::default();
    let Some(album_dir) = track_path.parent() else {
        return bundle;
    };
    collect_companion_in_dir(album_dir, false, &mut bundle);
    if let Some(artist_dir) = album_dir.parent() {
        collect_companion_in_dir(artist_dir, true, &mut bundle);
    }
    bundle
}

fn collect_companion_in_dir(dir: &Path, include_folder_portrait: bool, bundle: &mut ArtistArtBundle) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_file() && is_supported_image(p))
        .collect();
    files.sort();

    for path in files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem == "artist"
            || stem == "portrait"
            || (include_folder_portrait && stem == "folder")
        {
            bundle.portraits.push(path);
        } else if stem.starts_with("fanart")
            || stem.starts_with("backdrop")
            || stem.starts_with("artist_banner")
            || (include_folder_portrait && stem.starts_with("banner"))
        {
            bundle.backdrops.push(path);
        }
    }
}

pub fn resolve_artist_art(
    artist: &str,
    track_path: Option<&Path>,
    index: Option<&ArtistArtIndex>,
) -> ArtistArtBundle {
    let mut bundle = ArtistArtBundle::default();
    if let Some(idx) = index
        && let Some(found) = idx.get(artist)
    {
        bundle.merge_from(found.clone());
    }
    if let Some(path) = track_path {
        bundle.merge_from(discover_companion_artist_art(path));
    }
    bundle
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(suffix: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!("kassette_artist_art_{suffix}_{unique}"));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_track(artist: &str, path: PathBuf) -> Track {
        let mut tags = TagMap::default();
        tags.add("ARTIST", artist);
        Track {
            id: TrackId(1),
            path,
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            in_library: true,
            audio: AudioProperties {
                codec: "FLAC".into(),
                sample_rate: 44100,
                channels: 2,
                bit_depth: Some(16),
                bitrate_kbps: None,
                duration_ms: 180_000,
            },
            replay_gain: ReplayGainInfo::default(),
            rating: None,
            play_count: 0,
            tags,
        }
    }

    #[test]
    fn normalizes_punctuation_and_extracts_primary_multi_artist() {
        assert_eq!(normalize_artist_key("AC/DC"), "ac dc");
        assert_eq!(normalize_artist_key("AC_DC"), "ac dc");
        assert_eq!(normalize_artist_key("Björk"), "björk");

        let trk = make_track("Fred again..; Anderson .Paak", PathBuf::from("/music/track.flac"));
        assert_eq!(
            primary_artist_for_art(&trk).as_deref(),
            Some("Fred again..")
        );
    }

    #[test]
    fn index_and_companion_resolve_portraits_and_backdrops() {
        let tmp = TempDirGuard::new("index");
        let artists_dir = tmp.0.join("artists");
        let daft_dir = artists_dir.join("Daft Punk");
        std::fs::create_dir_all(&daft_dir).unwrap();
        std::fs::write(artists_dir.join("AC_DC.jpg"), b"x").unwrap();
        std::fs::write(daft_dir.join("artist.png"), b"x").unwrap();
        std::fs::write(daft_dir.join("fanart_01.jpg"), b"x").unwrap();
        std::fs::write(daft_dir.join("fanart_02.webp"), b"x").unwrap();

        let index = ArtistArtIndex::build(&artists_dir);
        let acdc = index.get("AC/DC").expect("AC/DC matched via AC_DC.jpg");
        assert_eq!(acdc.portraits.len(), 1);
        assert_eq!(acdc.backdrop_paths().len(), 1); // falls back to portrait

        let daft = index.get("Daft Punk").expect("Daft Punk folder indexed");
        assert_eq!(daft.portraits.len(), 1);
        assert_eq!(daft.backdrop_paths().len(), 2);

        // Companion fallback in Artist/Album/track.flac
        let album_dir = tmp.0.join("library").join("Boards of Canada").join("Geogaddi");
        std::fs::create_dir_all(&album_dir).unwrap();
        let parent_dir = album_dir.parent().unwrap();
        std::fs::write(parent_dir.join("folder.jpg"), b"x").unwrap();
        std::fs::write(parent_dir.join("fanart.jpg"), b"x").unwrap();
        // Album folder.jpg should NOT be treated as artist portrait:
        std::fs::write(album_dir.join("folder.jpg"), b"album").unwrap();

        let trk_path = album_dir.join("01.flac");
        let resolved = resolve_artist_art("Boards of Canada", Some(&trk_path), Some(&index));
        assert_eq!(
            resolved.primary_portrait(),
            Some(parent_dir.join("folder.jpg").as_path())
        );
        assert_eq!(
            resolved.backdrop_paths(),
            &[parent_dir.join("fanart.jpg")]
        );
    }
}
