use crate::artist_fetch::musicbrainz::{MB_USER_AGENT, fetch_mb_json};
use crate::http::{build_http_agent, url_encode_component};
use crate::md5::md5_hex;
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use rb_core::Track;
use rb_library::artist_art::normalize_artist_key;
use rb_library::cover_art::extract_album_art;
use rb_library::image_header::{detect_image_mime, parse_image_dimensions};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const IMGBB_EXPIRATION_SECS: u64 = 3600;
const IMGBB_CACHE_TTL: Duration = Duration::from_secs(3300);
const PUBLIC_HIT_TTL: Duration = Duration::from_secs(24 * 3600);
const PUBLIC_MISS_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_CACHE_ENTRIES: usize = 256;
const MAX_COVER_UPLOAD_DIM: u32 = 512;
const MAX_PASSTHROUGH_IMAGE_BYTES: usize = 300 * 1024;
const MAX_RAW_COVER_BYTES: usize = 16 * 1024 * 1024;
const IMGBB_UPLOAD_ENDPOINT: &str = "https://api.imgbb.com/1/upload";
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const COVER_USER_AGENT: &str = MB_USER_AGENT;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiscordCoverQuery {
    pub path: PathBuf,
    pub artist: String,
    pub album: String,
    pub title: String,
}

impl DiscordCoverQuery {
    pub fn from_track(track: &Track) -> Self {
        Self {
            path: track.path.clone(),
            artist: rb_titlefmt::resolve_field("artist", track).text,
            album: rb_titlefmt::resolve_field("album", track).text,
            title: rb_titlefmt::resolve_field("title", track).text,
        }
    }

    pub fn is_stream(&self) -> bool {
        let s = self.path.to_string_lossy();
        s.starts_with("http://") || s.starts_with("https://")
    }
}

#[derive(Clone)]
struct CachedCoverEntry {
    url: Option<String>,
    expires_at: Instant,
}

/// Resolves HTTPS cover art URLs for Discord Rich Presence with an in-memory TTL cache.
///
/// Mode is determined purely by whether an ImgBB API key is configured:
/// - With ImgBB API key: uploads local embedded/folder cover art to ImgBB with short expiration
///   and deduplicates uploads by cover image hash.
/// - Without ImgBB API key: queries public catalogs (iTunes -> Deezer -> MusicBrainz + Cover Art Archive).
pub struct DiscordCoverResolver {
    agent: ureq::Agent,
    imgbb_hash_cache: HashMap<String, CachedCoverEntry>,
    imgbb_path_cache: HashMap<(PathBuf, String), CachedCoverEntry>,
    public_cache: HashMap<(String, String, String), CachedCoverEntry>,
}

impl Default for DiscordCoverResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscordCoverResolver {
    pub fn new() -> Self {
        Self {
            agent: build_http_agent(HTTP_TIMEOUT, COVER_USER_AGENT),
            imgbb_hash_cache: HashMap::new(),
            imgbb_path_cache: HashMap::new(),
            public_cache: HashMap::new(),
        }
    }

    /// Resolves an HTTPS cover art URL for `query`. Blocking; intended for a background worker thread.
    pub fn resolve(&mut self, query: &DiscordCoverQuery, imgbb_api_key: &str) -> Option<String> {
        let key = imgbb_api_key.trim();
        if !key.is_empty() {
            self.resolve_imgbb(query, key)
        } else {
            self.resolve_public(query)
        }
    }

    fn resolve_imgbb(&mut self, query: &DiscordCoverQuery, api_key: &str) -> Option<String> {
        if query.is_stream() {
            return None;
        }
        let now = Instant::now();
        let key_sig = md5_hex(api_key.as_bytes());
        let path_key = (query.path.clone(), key_sig.clone());
        if let Some(cached) = cache_get(&self.imgbb_path_cache, &path_key, now) {
            return cached;
        }

        let raw_bytes = extract_album_art(&query.path)?;
        if raw_bytes.is_empty() || raw_bytes.len() > MAX_RAW_COVER_BYTES {
            return None;
        }
        let img_sig = format!("{key_sig}:{}:{}", raw_bytes.len(), md5_hex(&raw_bytes));
        if let Some(cached) = cache_get(&self.imgbb_hash_cache, &img_sig, now) {
            cache_insert(
                &mut self.imgbb_path_cache,
                path_key,
                cached.clone(),
                now + IMGBB_CACHE_TTL,
            );
            return cached;
        }

        let prepared = prepare_cover_for_upload(&raw_bytes)?;
        match upload_to_imgbb(&self.agent, api_key, &prepared, IMGBB_EXPIRATION_SECS) {
            Ok(url) => {
                let exp = Instant::now() + IMGBB_CACHE_TTL;
                cache_insert(&mut self.imgbb_hash_cache, img_sig, Some(url.clone()), exp);
                cache_insert(&mut self.imgbb_path_cache, path_key, Some(url.clone()), exp);
                Some(url)
            }
            Err(e) => {
                tracing::debug!(
                    "Discord ImgBB cover upload failed for '{}': {e}",
                    query.path.display()
                );
                None
            }
        }
    }

    fn resolve_public(&mut self, query: &DiscordCoverQuery) -> Option<String> {
        let artist = primary_artist_name(&query.artist);
        let album = query.album.trim();
        let title = query.title.trim();

        let norm_artist = normalize_artist_key(artist);
        let norm_album = normalize_artist_key(album);
        let norm_title = if norm_album.is_empty() {
            normalize_artist_key(title)
        } else {
            String::new()
        };
        if norm_artist.is_empty() && norm_album.is_empty() && norm_title.is_empty() {
            return None;
        }

        let cache_key = (norm_artist, norm_album, norm_title);
        let now = Instant::now();
        if let Some(cached) = cache_get(&self.public_cache, &cache_key, now) {
            return cached;
        }

        let found = lookup_public_cover(&self.agent, artist, album, title);
        let ttl = if found.is_some() {
            PUBLIC_HIT_TTL
        } else {
            PUBLIC_MISS_TTL
        };
        cache_insert(&mut self.public_cache, cache_key, found.clone(), now + ttl);
        found
    }
}

fn cache_get<K: Eq + std::hash::Hash>(
    map: &HashMap<K, CachedCoverEntry>,
    key: &K,
    now: Instant,
) -> Option<Option<String>> {
    let entry = map.get(key)?;
    if entry.expires_at > now {
        Some(entry.url.clone())
    } else {
        None
    }
}

fn cache_insert<K: Eq + std::hash::Hash + Clone>(
    map: &mut HashMap<K, CachedCoverEntry>,
    key: K,
    url: Option<String>,
    expires_at: Instant,
) {
    let now = Instant::now();
    if map.len() >= MAX_CACHE_ENTRIES {
        map.retain(|_, v| v.expires_at > now);
        if map.len() >= MAX_CACHE_ENTRIES
            && let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, v)| v.expires_at)
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        }
    }
    map.insert(key, CachedCoverEntry { url, expires_at });
}

fn primary_artist_name(raw: &str) -> &str {
    raw.split("; ").next().unwrap_or(raw).trim()
}

/// Prepares local cover art bytes for fast upload: keeps already-small PNG/JPEG covers up to
/// 512x512 as-is, and resizes/re-encodes larger or other-format images to 512px JPEG.
pub fn prepare_cover_for_upload(raw_bytes: &[u8]) -> Option<Vec<u8>> {
    if raw_bytes.is_empty() || raw_bytes.len() > MAX_RAW_COVER_BYTES {
        return None;
    }
    if raw_bytes.len() <= MAX_PASSTHROUGH_IMAGE_BYTES
        && detect_image_mime(raw_bytes).is_some()
        && let Some((w, h)) = parse_image_dimensions(raw_bytes)
        && w <= MAX_COVER_UPLOAD_DIM
        && h <= MAX_COVER_UPLOAD_DIM
    {
        return Some(raw_bytes.to_vec());
    }

    let img = image::load_from_memory(raw_bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    let scaled = if w > MAX_COVER_UPLOAD_DIM || h > MAX_COVER_UPLOAD_DIM {
        img.resize(MAX_COVER_UPLOAD_DIM, MAX_COVER_UPLOAD_DIM, FilterType::Triangle)
    } else {
        img
    };
    let rgb = scaled.to_rgb8();
    let (rw, rh) = (rgb.width(), rgb.height());
    let mut out = Vec::with_capacity(32 * 1024);
    JpegEncoder::new_with_quality(&mut out, 85)
        .write_image(rgb.as_raw(), rw, rh, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[derive(Deserialize)]
struct ImgbbResp {
    #[serde(default)]
    success: bool,
    data: Option<ImgbbData>,
    error: Option<ImgbbError>,
}

#[derive(Deserialize)]
struct ImgbbData {
    #[serde(default)]
    url: String,
    #[serde(default)]
    display_url: String,
}

#[derive(Deserialize)]
struct ImgbbError {
    #[serde(default)]
    message: String,
}

pub fn parse_imgbb_upload_response(json_body: &str) -> Result<String, String> {
    let resp: ImgbbResp = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing ImgBB response JSON: {e}"))?;
    if !resp.success {
        let msg = resp
            .error
            .map(|e| e.message)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "upload rejected".to_string());
        return Err(format!("ImgBB upload failed: {msg}"));
    }
    let Some(data) = resp.data else {
        return Err("ImgBB response missing data".to_string());
    };
    let candidate = if !data.url.trim().is_empty() {
        data.url.trim()
    } else {
        data.display_url.trim()
    };
    if let Some(url) = normalize_https_url(candidate) {
        Ok(url)
    } else {
        Err("ImgBB response missing valid image URL".to_string())
    }
}

fn upload_to_imgbb(
    agent: &ureq::Agent,
    api_key: &str,
    image_bytes: &[u8],
    expiration_secs: u64,
) -> Result<String, String> {
    let b64 = encode_base64(image_bytes);
    let exp = expiration_secs.clamp(60, 15_552_000).to_string();
    let mut resp = agent
        .post(IMGBB_UPLOAD_ENDPOINT)
        .query("key", api_key)
        .query("expiration", &exp)
        .send_form([("image", b64.as_str())])
        .map_err(|e| format!("ImgBB HTTP error: {e}"))?;
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("ImgBB body read error: {e}"))?;
    parse_imgbb_upload_response(&body)
}

fn normalize_https_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.starts_with("https://") {
        Some(t.to_string())
    } else if let Some(rest) = t.strip_prefix("http://") {
        Some(format!("https://{rest}"))
    } else {
        None
    }
}

fn strip_parenthetical_edition(s: &str) -> &str {
    for open in ['(', '['] {
        if let Some(idx) = s.find(open) {
            let head = s[..idx].trim();
            if !head.is_empty() {
                return head;
            }
        }
    }
    s.trim()
}

fn names_match(candidate: &str, target: &str) -> bool {
    let c = normalize_artist_key(candidate);
    let t = normalize_artist_key(target);
    if c.is_empty() || t.is_empty() {
        return false;
    }
    if c == t {
        return true;
    }
    let cs = normalize_artist_key(strip_parenthetical_edition(candidate));
    let ts = normalize_artist_key(strip_parenthetical_edition(target));
    !cs.is_empty() && !ts.is_empty() && cs == ts
}

fn artist_matches_loose(candidate: &str, target: &str) -> bool {
    let c = normalize_artist_key(candidate);
    let t = normalize_artist_key(target);
    if c.is_empty() || t.is_empty() {
        return false;
    }
    c == t || c.contains(&t) || t.contains(&c)
}

fn lookup_public_cover(
    agent: &ureq::Agent,
    artist: &str,
    album: &str,
    title: &str,
) -> Option<String> {
    if let Some(url) = try_itunes_cover(agent, artist, album, title) {
        return Some(url);
    }
    if let Some(url) = try_deezer_cover(agent, artist, album, title) {
        return Some(url);
    }
    try_musicbrainz_caa_cover(agent, artist, album, title)
}

// ---------------------------------------------------------------------------
// 1. iTunes Search API
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ItunesSearchResp {
    #[serde(default)]
    results: Vec<ItunesItem>,
}

#[derive(Deserialize)]
struct ItunesItem {
    #[serde(rename = "artistName", default)]
    artist_name: String,
    #[serde(rename = "collectionName", default)]
    collection_name: String,
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artworkUrl100", default)]
    artwork_url_100: String,
}

fn upgrade_itunes_artwork_url(url: &str) -> Option<String> {
    let https = normalize_https_url(url)?;
    if https.contains("100x100bb") {
        Some(https.replacen("100x100bb", "600x600bb", 1))
    } else {
        Some(https)
    }
}

pub fn parse_itunes_album_cover(json_body: &str, artist: &str, album: &str) -> Option<String> {
    let resp: ItunesSearchResp = serde_json::from_str(json_body).ok()?;
    let target_album = album.trim();
    if target_album.is_empty() {
        return None;
    }
    let has_artist = !artist.trim().is_empty();
    let best = resp.results.iter().find(|item| {
        names_match(&item.collection_name, target_album)
            && (!has_artist || artist_matches_loose(&item.artist_name, artist))
            && !item.artwork_url_100.trim().is_empty()
    });
    best.and_then(|item| upgrade_itunes_artwork_url(&item.artwork_url_100))
}

pub fn parse_itunes_track_cover(json_body: &str, artist: &str, title: &str) -> Option<String> {
    let resp: ItunesSearchResp = serde_json::from_str(json_body).ok()?;
    let target_title = title.trim();
    if target_title.is_empty() {
        return None;
    }
    let has_artist = !artist.trim().is_empty();
    let best = resp.results.iter().find(|item| {
        names_match(&item.track_name, target_title)
            && (!has_artist || artist_matches_loose(&item.artist_name, artist))
            && !item.artwork_url_100.trim().is_empty()
    });
    best.and_then(|item| upgrade_itunes_artwork_url(&item.artwork_url_100))
}

fn fetch_json_url(agent: &ureq::Agent, url: &str) -> Option<String> {
    let mut resp = agent.get(url).call().ok()?;
    resp.body_mut().read_to_string().ok()
}

fn try_itunes_cover(
    agent: &ureq::Agent,
    artist: &str,
    album: &str,
    title: &str,
) -> Option<String> {
    let album = album.trim();
    if !album.is_empty() {
        let term = if artist.trim().is_empty() {
            album.to_string()
        } else {
            format!("{} {album}", artist.trim())
        };
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=album&limit=8",
            url_encode_component(&term)
        );
        if let Some(body) = fetch_json_url(agent, &url)
            && let Some(hit) = parse_itunes_album_cover(&body, artist, album)
        {
            return Some(hit);
        }
    }

    let title = title.trim();
    if !artist.trim().is_empty() && !title.is_empty() {
        let term = format!("{} {title}", artist.trim());
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit=8",
            url_encode_component(&term)
        );
        if let Some(body) = fetch_json_url(agent, &url) {
            return parse_itunes_track_cover(&body, artist, title);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 2. Deezer Search API
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct DeezerAlbumResp {
    #[serde(default)]
    data: Vec<DeezerAlbumItem>,
}

#[derive(Deserialize)]
struct DeezerAlbumItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    cover_xl: String,
    #[serde(default)]
    cover_big: String,
    artist: Option<DeezerNamedArtist>,
}

#[derive(Deserialize)]
struct DeezerTrackResp {
    #[serde(default)]
    data: Vec<DeezerTrackItem>,
}

#[derive(Deserialize)]
struct DeezerTrackItem {
    #[serde(default)]
    title: String,
    artist: Option<DeezerNamedArtist>,
    album: Option<DeezerAlbumCover>,
}

#[derive(Deserialize)]
struct DeezerNamedArtist {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct DeezerAlbumCover {
    #[serde(default)]
    cover_xl: String,
    #[serde(default)]
    cover_big: String,
}

fn valid_deezer_cover_url(url: &str) -> Option<String> {
    let https = normalize_https_url(url)?;
    if https.contains("/cover//")
        || https.ends_with("/cover/d41d8cd98f00b204e9800998ecf8427e-1000x1000-000000-80-0-0.jpg")
    {
        return None;
    }
    Some(https)
}

fn pick_deezer_cover(cover_xl: &str, cover_big: &str) -> Option<String> {
    valid_deezer_cover_url(cover_xl).or_else(|| valid_deezer_cover_url(cover_big))
}

pub fn parse_deezer_album_cover(json_body: &str, artist: &str, album: &str) -> Option<String> {
    let resp: DeezerAlbumResp = serde_json::from_str(json_body).ok()?;
    let target_album = album.trim();
    if target_album.is_empty() {
        return None;
    }
    let has_artist = !artist.trim().is_empty();
    resp.data.iter().find_map(|item| {
        let artist_name = item.artist.as_ref().map_or("", |a| a.name.as_str());
        if names_match(&item.title, target_album)
            && (!has_artist || artist_matches_loose(artist_name, artist))
        {
            pick_deezer_cover(&item.cover_xl, &item.cover_big)
        } else {
            None
        }
    })
}

pub fn parse_deezer_track_cover(json_body: &str, artist: &str, title: &str) -> Option<String> {
    let resp: DeezerTrackResp = serde_json::from_str(json_body).ok()?;
    let target_title = title.trim();
    if target_title.is_empty() {
        return None;
    }
    let has_artist = !artist.trim().is_empty();
    resp.data.iter().find_map(|item| {
        let artist_name = item.artist.as_ref().map_or("", |a| a.name.as_str());
        if names_match(&item.title, target_title)
            && (!has_artist || artist_matches_loose(artist_name, artist))
        {
            let alb = item.album.as_ref()?;
            pick_deezer_cover(&alb.cover_xl, &alb.cover_big)
        } else {
            None
        }
    })
}

fn try_deezer_cover(
    agent: &ureq::Agent,
    artist: &str,
    album: &str,
    title: &str,
) -> Option<String> {
    let album = album.trim();
    if !album.is_empty() {
        let q = if artist.trim().is_empty() {
            format!("album:\"{album}\"")
        } else {
            format!("artist:\"{}\" album:\"{album}\"", artist.trim())
        };
        let url = format!(
            "https://api.deezer.com/search/album?q={}&limit=8",
            url_encode_component(&q)
        );
        if let Some(body) = fetch_json_url(agent, &url)
            && let Some(hit) = parse_deezer_album_cover(&body, artist, album)
        {
            return Some(hit);
        }
    }

    let title = title.trim();
    if !artist.trim().is_empty() && !title.is_empty() {
        let q = format!("artist:\"{}\" track:\"{title}\"", artist.trim());
        let url = format!(
            "https://api.deezer.com/search/track?q={}&limit=8",
            url_encode_component(&q)
        );
        if let Some(body) = fetch_json_url(agent, &url) {
            return parse_deezer_track_cover(&body, artist, title);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 3. MusicBrainz + Cover Art Archive
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct MbReleaseSearchResp {
    #[serde(default)]
    releases: Vec<MbReleaseHit>,
}

#[derive(Deserialize)]
struct MbReleaseHit {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
    #[serde(rename = "cover-art-archive")]
    cover_art_archive: Option<MbCaaInfo>,
}

#[derive(Deserialize)]
struct MbArtistCredit {
    #[serde(default)]
    name: String,
    artist: Option<MbCreditArtist>,
}

#[derive(Deserialize)]
struct MbCreditArtist {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct MbCaaInfo {
    #[serde(default)]
    artwork: bool,
    #[serde(default)]
    front: bool,
}

fn mb_release_matches_artist(release: &MbReleaseHit, target_artist: &str) -> bool {
    if target_artist.trim().is_empty() {
        return true;
    }
    release.artist_credit.iter().any(|ac| {
        artist_matches_loose(&ac.name, target_artist)
            || ac
                .artist
                .as_ref()
                .is_some_and(|a| artist_matches_loose(&a.name, target_artist))
    })
}

pub fn parse_mb_release_id_with_caa(
    json_body: &str,
    artist: &str,
    album: &str,
) -> Option<String> {
    let resp: MbReleaseSearchResp = serde_json::from_str(json_body).ok()?;
    let target_album = album.trim();
    if target_album.is_empty() {
        return None;
    }
    resp.releases
        .into_iter()
        .find(|r| {
            !r.id.trim().is_empty()
                && names_match(&r.title, target_album)
                && mb_release_matches_artist(r, artist)
                && r.cover_art_archive
                    .as_ref()
                    .is_some_and(|c| c.front || c.artwork)
        })
        .map(|r| r.id)
}

fn clean_lucene_term(s: &str) -> String {
    s.replace('"', " ").trim().to_string()
}

fn try_musicbrainz_caa_cover(
    agent: &ureq::Agent,
    artist: &str,
    album: &str,
    title: &str,
) -> Option<String> {
    let album_q = if !album.trim().is_empty() {
        album.trim()
    } else {
        title.trim()
    };
    if album_q.is_empty() {
        return None;
    }
    let clean_album = clean_lucene_term(album_q);
    let clean_artist = clean_lucene_term(artist);
    let lucene = if clean_artist.is_empty() {
        format!("release:\"{clean_album}\"")
    } else {
        format!("artist:\"{clean_artist}\" AND release:\"{clean_album}\"")
    };
    let search_url = format!(
        "https://musicbrainz.org/ws/2/release/?query={}&fmt=json&limit=6",
        url_encode_component(&lucene)
    );
    let body = fetch_mb_json(agent, &search_url, "Discord CAA search").ok()?;
    let mbid = parse_mb_release_id_with_caa(&body, artist, album_q)?;
    let caa_url = format!("https://coverartarchive.org/release/{mbid}/front-500");
    if agent.head(&caa_url).call().is_ok() {
        Some(caa_url)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn encode_test_png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([40, 120, 200, 255]));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn prepare_cover_keeps_small_png_and_resizes_oversized_images() {
        let small = encode_test_png(256, 256);
        let prepared_small = prepare_cover_for_upload(&small).unwrap();
        assert_eq!(prepared_small, small);

        let large = encode_test_png(1200, 800);
        let prepared_large = prepare_cover_for_upload(&large).unwrap();
        let (rw, rh) = parse_image_dimensions(&prepared_large).unwrap();
        assert!(rw <= MAX_COVER_UPLOAD_DIM && rh <= MAX_COVER_UPLOAD_DIM);
        assert_eq!(rw, 512);
        assert_eq!(rh, 341);
    }

    #[test]
    fn parses_imgbb_success_and_error_responses() {
        let ok = r#"{
            "data": {
                "url": "https://i.ibb.co/abc123/cover.jpg",
                "display_url": "https://ibb.co/abc123"
            },
            "success": true,
            "status": 200
        }"#;
        assert_eq!(
            parse_imgbb_upload_response(ok).unwrap(),
            "https://i.ibb.co/abc123/cover.jpg"
        );

        let err = r#"{
            "status_code": 400,
            "error": { "message": "Invalid API v1 key." },
            "success": false
        }"#;
        let msg = parse_imgbb_upload_response(err).unwrap_err();
        assert!(msg.contains("Invalid API v1 key."));
    }

    #[test]
    fn parses_itunes_album_and_track_covers_and_upgrades_size() {
        let album_json = r#"{
            "results": [
                {
                    "artistName": "Wrong Artist",
                    "collectionName": "Noisia & Phace",
                    "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/wrong/100x100bb.jpg"
                },
                {
                    "artistName": "Ay Yola",
                    "collectionName": "Ural Batyr (Deluxe Edition)",
                    "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/real/100x100bb.jpg"
                }
            ]
        }"#;
        assert_eq!(
            parse_itunes_album_cover(album_json, "Ay Yola", "Ural Batyr").as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/real/600x600bb.jpg")
        );
        assert_eq!(
            parse_itunes_album_cover(album_json, "Other", "Ural Batyr"),
            None
        );

        let song_json = r#"{
            "results": [{
                "artistName": "Venetian Snares",
                "trackName": "Hajnal",
                "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/rossz/100x100bb.jpg"
            }]
        }"#;
        assert_eq!(
            parse_itunes_track_cover(song_json, "Venetian Snares", "Hajnal").as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/rossz/600x600bb.jpg")
        );
    }

    #[test]
    fn parses_deezer_covers_ignoring_placeholders() {
        let album_json = r#"{
            "data": [
                {
                    "title": "Ural Batyr",
                    "cover_xl": "https://e-cdns-images.dzcdn.net/images/cover/d41d8cd98f00b204e9800998ecf8427e-1000x1000-000000-80-0-0.jpg",
                    "cover_big": "",
                    "artist": { "name": "Ay Yola" }
                },
                {
                    "title": "Ural Batyr",
                    "cover_xl": "http://cdn-images.dzcdn.net/images/cover/deadbeef/1000x1000-000000-80-0-0.jpg",
                    "cover_big": "",
                    "artist": { "name": "Ay Yola" }
                }
            ]
        }"#;
        assert_eq!(
            parse_deezer_album_cover(album_json, "Ay Yola", "Ural Batyr").as_deref(),
            Some("https://cdn-images.dzcdn.net/images/cover/deadbeef/1000x1000-000000-80-0-0.jpg")
        );
    }

    #[test]
    fn parses_musicbrainz_release_with_cover_art_archive_flag() {
        let mb_json = r#"{
            "releases": [
                {
                    "id": "no-art-id",
                    "title": "Rossz Csillag Alatt Született",
                    "artist-credit": [{ "name": "Venetian Snares" }],
                    "cover-art-archive": { "artwork": false, "front": false }
                },
                {
                    "id": "valid-mbid-1234",
                    "title": "Rossz Csillag Alatt Született",
                    "artist-credit": [{ "name": "Venetian Snares" }],
                    "cover-art-archive": { "artwork": true, "front": true }
                }
            ]
        }"#;
        assert_eq!(
            parse_mb_release_id_with_caa(
                mb_json,
                "Venetian Snares",
                "Rossz Csillag Alatt Született"
            )
            .as_deref(),
            Some("valid-mbid-1234")
        );
    }

    #[test]
    fn ttl_cache_respects_expiration_and_capacity() {
        let mut cache: HashMap<String, CachedCoverEntry> = HashMap::new();
        let now = Instant::now();
        cache_insert(
            &mut cache,
            "alive".into(),
            Some("https://example.com/a.jpg".into()),
            now + Duration::from_secs(60),
        );
        cache_insert(
            &mut cache,
            "expired".into(),
            Some("https://example.com/b.jpg".into()),
            now - Duration::from_secs(1),
        );
        assert_eq!(
            cache_get(&cache, &"alive".to_string(), now),
            Some(Some("https://example.com/a.jpg".into()))
        );
        assert_eq!(cache_get(&cache, &"expired".to_string(), now), None);
    }
}
