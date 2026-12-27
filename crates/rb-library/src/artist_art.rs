use crate::image_header::detect_image_mime;
use lofty::picture::MimeType;
use rb_core::Track;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// Default local artist image folder next to the library database.
pub fn default_artist_art_folder(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("artist_art")
}

/// Sanitizes an artist name into a safe single directory component.
pub fn sanitize_artist_folder_name(artist: &str) -> String {
    let mut out = String::with_capacity(artist.len());
    for ch in artist.trim().chars() {
        if ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim_end_matches(['.', ' ']).trim_start();
    if trimmed.is_empty() {
        "_unknown_artist".to_string()
    } else {
        trimmed.to_string()
    }
}

fn extension_for_image_bytes(bytes: &[u8]) -> Result<&'static str, String> {
    match detect_image_mime(bytes) {
        Some(MimeType::Png) => Ok("png"),
        Some(MimeType::Jpeg) => Ok("jpg"),
        Some(MimeType::Unknown(ref s)) if s == "image/webp" => Ok("webp"),
        _ => Err("Unsupported image format (expected JPG, PNG, or WebP)".to_string()),
    }
}

fn has_existing_portrait(dir: &Path) -> bool {
    IMAGE_EXTS.iter().any(|ext| {
        dir.join(format!("artist.{ext}")).is_file()
            || dir.join(format!("folder.{ext}")).is_file()
            || dir.join(format!("portrait.{ext}")).is_file()
    })
}

fn find_identical_existing_image(dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let target_len = bytes.len() as u64;
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            tracing::warn!("Failed to read artist image dir '{}': {e}", dir.display());
            return None;
        }
    };
    for entry_res in rd {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(
                    "Failed reading entry in artist image dir '{}': {e}",
                    dir.display()
                );
                continue;
            }
        };
        let p = entry.path();
        if !p.is_file() || !is_supported_image(&p) {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("Failed to stat artist image '{}': {e}", p.display());
                continue;
            }
        };
        if meta.len() == target_len {
            match std::fs::read(&p) {
                Ok(existing) if existing == bytes => return Some(p),
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("Failed to read artist image '{}': {e}", p.display());
                }
            }
        }
    }
    None
}

/// Saves raw image bytes into `root/<Artist>/artist.<ext>` (or `fanart_NN.<ext>` if a portrait
/// already exists so extra images build a slideshow without overwriting the primary portrait).
pub fn save_artist_image_bytes(
    root: &Path,
    artist: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let ext = extension_for_image_bytes(bytes)?;
    let artist_dir = root.join(sanitize_artist_folder_name(artist));
    std::fs::create_dir_all(&artist_dir)
        .map_err(|e| format!("Failed to create {}: {e}", artist_dir.display()))?;

    if let Some(existing) = find_identical_existing_image(&artist_dir, bytes) {
        return Ok(existing);
    }

    let dest = if !has_existing_portrait(&artist_dir) {
        artist_dir.join(format!("artist.{ext}"))
    } else {
        let mut chosen = None;
        for idx in 1..=999_u32 {
            let taken = IMAGE_EXTS
                .iter()
                .any(|e| artist_dir.join(format!("fanart_{idx:02}.{e}")).is_file());
            if !taken {
                chosen = Some(artist_dir.join(format!("fanart_{idx:02}.{ext}")));
                break;
            }
        }
        chosen.ok_or_else(|| "Artist fanart folder reached 999 image limit".to_string())?
    };

    std::fs::write(&dest, bytes)
        .map_err(|e| format!("Failed to write {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Reads an image file from disk and saves it into the managed artist artwork folder.
pub fn save_artist_image_file(
    root: &Path,
    artist: &str,
    src_path: &Path,
) -> Result<PathBuf, String> {
    let bytes = std::fs::read(src_path)
        .map_err(|e| format!("Failed to read {}: {e}", src_path.display()))?;
    save_artist_image_bytes(root, artist, &bytes)
}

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

    /// Returns all unique artist image paths (`backdrops` first, then `portraits`) for slideshows.
    pub fn all_slideshow_paths(&self) -> Vec<PathBuf> {
        let mut out = self.backdrops.clone();
        push_unique(&mut out, self.portraits.clone());
        out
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

    pub fn upsert_saved_image(&mut self, artist: &str, path: PathBuf) {
        let key = normalize_artist_key(artist);
        if key.is_empty() {
            return;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut bundle = ArtistArtBundle::default();
        if stem == "artist" || stem == "folder" || stem == "portrait" || stem == "thumb" || stem == "cover" {
            bundle.portraits.push(path);
        } else {
            bundle.backdrops.push(path);
        }
        self.entries.entry(key).or_default().merge_from(bundle);
    }

    /// Scans `root` (top-level `<Artist>.<ext>` files and `<Artist>/` subfolders) into an in-memory index.
    pub fn build(root: &Path) -> Self {
        let mut entries: HashMap<String, ArtistArtBundle> = HashMap::new();
        let read_dir = match std::fs::read_dir(root) {
            Ok(rd) => rd,
            Err(e) => {
                if root.exists() {
                    tracing::warn!("Failed to read artist art folder '{}': {e}", root.display());
                } else {
                    tracing::debug!("Artist art folder '{}' does not exist yet: {e}", root.display());
                }
                return Self::default();
            }
        };

        let mut children: Vec<PathBuf> = read_dir
            .filter_map(|e| match e {
                Ok(entry) => Some(entry.path()),
                Err(err) => {
                    tracing::warn!("Failed to read entry in artist art folder '{}': {err}", root.display());
                    None
                }
            })
            .collect();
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

fn collect_sorted_images(dir: &Path) -> Vec<PathBuf> {
    let read_dir = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            tracing::warn!("Failed to read image directory '{}': {e}", dir.display());
            return Vec::new();
        }
    };
    let mut files: Vec<PathBuf> = read_dir
        .filter_map(|e| match e {
            Ok(entry) => Some(entry.path()),
            Err(err) => {
                tracing::warn!("Failed to read entry in '{}': {err}", dir.display());
                None
            }
        })
        .filter(|p| p.is_file() && is_supported_image(p))
        .collect();
    files.sort();
    files
}

fn scan_artist_subfolder(dir: &Path) -> ArtistArtBundle {
    let mut bundle = ArtistArtBundle::default();
    let files = collect_sorted_images(dir);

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

/// Splits a raw artist credit into candidate names (`"; "` values first, then individual parts
/// split on `", "`, `" & "`, `" feat. "`, `" ft. "`, `" featuring "`, `" vs. "`, `" x "`).
/// Keeps full compound names first so artists like `"Tyler, The Creator"` still match intact.
pub fn split_artist_credit_parts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |name: &str| {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = normalize_artist_key(trimmed);
        if !key.is_empty() && !out.iter().any(|s: &String| normalize_artist_key(s) == key) {
            out.push(trimmed.to_string());
        }
    };

    for semi in raw.split("; ") {
        push_unique(semi);
    }
    let seps = [
        ", ",
        " & ",
        " feat. ",
        " ft. ",
        " featuring ",
        " Feat. ",
        " Ft. ",
        " vs. ",
        " x ",
        " / ",
    ];
    for semi in raw.split("; ") {
        let mut queue = vec![semi.trim()];
        for sep in seps {
            let mut next = Vec::with_capacity(queue.len());
            for item in queue {
                for piece in item.split(sep) {
                    next.push(piece.trim());
                }
            }
            queue = next;
        }
        for piece in queue {
            push_unique(piece);
        }
    }
    out
}

/// Returns ordered artist names to try when resolving or auto-fetching artist artwork for a track.
pub fn artist_art_candidates(track: &Track) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["ARTIST", "ALBUM ARTIST", "ALBUMARTIST"] {
        for val in track.tags.get_all(key) {
            for candidate in split_artist_credit_parts(val) {
                let norm = normalize_artist_key(&candidate);
                if !norm.is_empty() && !out.iter().any(|s: &String| normalize_artist_key(s) == norm) {
                    out.push(candidate);
                }
            }
        }
    }
    out
}

/// Discovers artist portrait and fanart files located in `album_dir` or its parent artist directory.
pub fn discover_companion_artist_art_in_dir(album_dir: &Path) -> ArtistArtBundle {
    let mut bundle = ArtistArtBundle::default();
    collect_companion_in_dir(album_dir, false, &mut bundle);
    if let Some(artist_dir) = album_dir.parent() {
        collect_companion_in_dir(artist_dir, true, &mut bundle);
    }
    bundle
}

/// Discovers artist portrait and fanart files located alongside the album or its parent artist directory.
pub fn discover_companion_artist_art(track_path: &Path) -> ArtistArtBundle {
    let Some(album_dir) = track_path.parent() else {
        return ArtistArtBundle::default();
    };
    discover_companion_artist_art_in_dir(album_dir)
}

fn collect_companion_in_dir(dir: &Path, include_folder_portrait: bool, bundle: &mut ArtistArtBundle) {
    let files = collect_sorted_images(dir);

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
        let collab = make_track("Billx, Otyken", PathBuf::from("/music/collab.flac"));
        assert_eq!(
            artist_art_candidates(&collab),
            vec![
                "Billx, Otyken".to_string(),
                "Billx".to_string(),
                "Otyken".to_string(),
            ]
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

    #[test]
    fn save_artist_image_creates_portrait_then_numbered_fanart() {
        let tmp = TempDirGuard::new("save");
        let root = tmp.0.join("artist_art");
        let png_hdr = b"\x89PNG\r\n\x1a\nfake_png_body";
        let jpg_hdr = [0xFF_u8, 0xD8, 0xFF, 0xE0, 0x00];

        let p1 = save_artist_image_bytes(&root, "AC/DC", png_hdr).unwrap();
        assert_eq!(p1.file_name().and_then(|s| s.to_str()), Some("artist.png"));
        assert!(p1.is_file());

        let p2 = save_artist_image_bytes(&root, "AC/DC", &jpg_hdr).unwrap();
        assert_eq!(p2.file_name().and_then(|s| s.to_str()), Some("fanart_01.jpg"));
        assert!(p2.is_file());

        let mut idx = ArtistArtIndex::default();
        idx.upsert_saved_image("AC/DC", p1.clone());
        idx.upsert_saved_image("AC/DC", p2.clone());
        let bundle = idx.get("AC/DC").unwrap();
        assert_eq!(bundle.primary_portrait(), Some(p1.as_path()));
        assert_eq!(bundle.backdrop_paths(), std::slice::from_ref(&p2));
        assert_eq!(bundle.all_slideshow_paths(), vec![p2.clone(), p1.clone()]);

        // Re-saving identical bytes dedupes instead of writing fanart_02.
        let p2_dup = save_artist_image_bytes(&root, "AC/DC", &jpg_hdr).unwrap();
        assert_eq!(p2_dup, p2);

        assert!(save_artist_image_bytes(&root, "AC/DC", b"not an image").is_err());
    }
}
