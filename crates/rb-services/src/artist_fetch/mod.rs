mod deezer;
pub(crate) mod musicbrainz;

pub use deezer::extract_deezer_artist_image_url;
pub use musicbrainz::{
    extract_mb_artist_id, extract_p18_filename_from_wikidata, extract_p18_filenames_from_wikidata,
    extract_wikidata_qid_from_mb,
};
pub use rb_library::image_header::parse_image_dimensions;

use crate::http::build_http_agent;
use deezer::{DeezerFetchResult, try_deezer_artist_photo};
use musicbrainz::try_mb_wikidata_artist_photos;
use rb_library::image_header::detect_image_mime;
use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MIN_ARTIST_IMAGE_SIDE: u32 = 400;

pub(super) fn download_image_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("Failed downloading artist image: {e}"))?;
    let mut bytes = Vec::with_capacity(64 * 1024);
    resp.body_mut()
        .as_reader()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed reading artist image body: {e}"))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "Artist image exceeds {} MB limit",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    if detect_image_mime(&bytes).is_none() {
        return Err("Downloaded artist image has unsupported format".to_string());
    }
    if let Some((w, h)) = parse_image_dimensions(&bytes)
        && w.max(h) < MIN_ARTIST_IMAGE_SIDE
    {
        return Err(format!(
            "Downloaded artist image too small ({w}x{h} < {MIN_ARTIST_IMAGE_SIDE}px)"
        ));
    }
    Ok(bytes)
}

fn combine_fetched_artist_images(
    wikidata_imgs: Vec<Vec<u8>>,
    deezer_pick: DeezerFetchResult,
) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut push_unique = |bytes: Vec<u8>| {
        if !out.iter().any(|existing| existing == &bytes) {
            out.push(bytes);
        }
    };
    match deezer_pick {
        DeezerFetchResult::Xl(dz_bytes) => {
            // Put Deezer 1900x1900 square promo first (`artist.<ext>` portrait),
            // followed by all Wikidata 2560px landscape/gallery shots (`fanart_01..`).
            push_unique(dz_bytes);
            for wd in wikidata_imgs {
                push_unique(wd);
            }
        }
        DeezerFetchResult::Big(big_bytes) => {
            if wikidata_imgs.is_empty() {
                push_unique(big_bytes);
            } else {
                for wd in wikidata_imgs {
                    push_unique(wd);
                }
            }
        }
        DeezerFetchResult::None => {
            for wd in wikidata_imgs {
                push_unique(wd);
            }
        }
        DeezerFetchResult::TransientError(err) => {
            tracing::debug!(
                "Combining artist images with Wikidata only; Deezer transient error dropped: {err}"
            );
            for wd in wikidata_imgs {
                push_unique(wd);
            }
        }
    }
    out
}

/// Fetches all available high-resolution artist images from Deezer (`1900x1900` upgraded from
/// `picture_xl`) and MusicBrainz+Wikidata (`2560px`) concurrently, delivering each source batch
/// to `on_batch` as soon as it arrives so UI updates in ~200ms without stalling on MusicBrainz.
pub fn fetch_artist_images_streaming(
    artist: &str,
    mut on_batch: impl FnMut(Vec<Vec<u8>>),
) -> Result<usize, String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }

    enum FetchSourceMsg {
        Deezer(DeezerFetchResult),
        Wikidata(Result<Vec<Vec<u8>>, String>),
    }

    let (tx, rx) = mpsc::channel::<FetchSourceMsg>();
    let mut emitted: Vec<Vec<u8>> = Vec::new();
    let mut pending_big: Option<Vec<u8>> = None;
    let mut mb_err: Option<String> = None;
    let mut dz_err: Option<String> = None;

    std::thread::scope(|s| {
        let tx_dz = tx.clone();
        let dz_handle = s.spawn(move || {
            let deezer_agent = build_http_agent(
                Duration::from_secs(8),
                concat!("Sonde/", env!("CARGO_PKG_VERSION"), " (Desktop Audio Player)"),
            );
            if tx_dz
                .send(FetchSourceMsg::Deezer(try_deezer_artist_photo(
                    &deezer_agent,
                    trimmed,
                )))
                .is_err()
            {
                tracing::debug!("Artist fetch streaming receiver dropped before Deezer finished for '{trimmed}'");
            }
        });
        let tx_mb = tx;
        let mb_handle = s.spawn(move || {
            if tx_mb
                .send(FetchSourceMsg::Wikidata(try_mb_wikidata_artist_photos(
                    trimmed,
                )))
                .is_err()
            {
                tracing::debug!("Artist fetch streaming receiver dropped before MusicBrainz finished for '{trimmed}'");
            }
        });

        for _ in 0..2 {
            let Ok(msg) = rx.recv() else {
                tracing::warn!("Artist fetch streaming channel closed early for '{trimmed}'");
                break;
            };
            match msg {
                FetchSourceMsg::Deezer(DeezerFetchResult::Xl(dz_bytes)) => {
                    if !emitted.iter().any(|b| b == &dz_bytes) {
                        emitted.push(dz_bytes.clone());
                        on_batch(vec![dz_bytes]);
                    }
                }
                FetchSourceMsg::Deezer(DeezerFetchResult::Big(big_bytes)) => {
                    pending_big = Some(big_bytes);
                }
                FetchSourceMsg::Deezer(DeezerFetchResult::None) => {}
                FetchSourceMsg::Deezer(DeezerFetchResult::TransientError(e)) => {
                    dz_err = Some(e);
                }
                FetchSourceMsg::Wikidata(Ok(wd_imgs)) => {
                    let mut fresh = Vec::new();
                    for bytes in wd_imgs {
                        if !emitted.iter().any(|b| b == &bytes) {
                            emitted.push(bytes.clone());
                            fresh.push(bytes);
                        }
                    }
                    if !fresh.is_empty() {
                        on_batch(fresh);
                    }
                }
                FetchSourceMsg::Wikidata(Err(e)) => {
                    mb_err = Some(e);
                }
            }
        }
        if let Err(panic) = dz_handle.join() {
            tracing::error!("Deezer artist fetch worker panicked for '{trimmed}': {panic:?}");
            dz_err.get_or_insert_with(|| "Deezer artist fetch worker panicked".to_string());
        }
        if let Err(panic) = mb_handle.join() {
            tracing::error!("MusicBrainz+Wikidata artist fetch worker panicked for '{trimmed}': {panic:?}");
            mb_err.get_or_insert_with(|| "MusicBrainz+Wikidata worker panicked".to_string());
        }
    });

    if emitted.is_empty()
        && let Some(big) = pending_big
    {
        emitted.push(big.clone());
        on_batch(vec![big]);
    }

    if !emitted.is_empty() {
        if let Some(ref err) = mb_err {
            tracing::debug!("MusicBrainz+Wikidata error ignored for '{trimmed}' (Deezer succeeded): {err}");
        }
        if let Some(ref err) = dz_err {
            tracing::debug!("Deezer error ignored for '{trimmed}' (MusicBrainz succeeded): {err}");
        }
        return Ok(emitted.len());
    }

    match (mb_err, dz_err) {
        (Some(mb), Some(dz)) => {
            tracing::debug!("Both artist photo sources failed for '{trimmed}': MB={mb}; Deezer={dz}");
            Err(mb)
        }
        (Some(err), None) | (None, Some(err)) => Err(err),
        (None, None) => Ok(0),
    }
}

/// Fetches all available high-resolution artist images from MusicBrainz+Wikidata (up to 2560px)
/// and Deezer (`1900x1900` upgraded from `picture_xl`) in parallel without discarding one for the other.
pub fn fetch_artist_images(artist: &str) -> Result<Vec<Vec<u8>>, String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let (mb_result, deezer_pick) = std::thread::scope(|s| {
        let mb_handle = s.spawn(|| try_mb_wikidata_artist_photos(trimmed));
        let dz_handle = s.spawn(|| {
            let deezer_agent = build_http_agent(
                Duration::from_secs(8),
                concat!("Sonde/", env!("CARGO_PKG_VERSION"), " (Desktop Audio Player)"),
            );
            try_deezer_artist_photo(&deezer_agent, trimmed)
        });
        let mb_res = match mb_handle.join() {
            Ok(res) => res,
            Err(panic) => {
                tracing::error!("MusicBrainz+Wikidata worker panicked for '{trimmed}': {panic:?}");
                Err("MusicBrainz+Wikidata worker panicked".to_string())
            }
        };
        let dz_res = match dz_handle.join() {
            Ok(res) => res,
            Err(panic) => {
                tracing::error!("Deezer artist worker panicked for '{trimmed}': {panic:?}");
                DeezerFetchResult::TransientError("Deezer artist worker panicked".to_string())
            }
        };
        (mb_res, dz_res)
    });

    match (mb_result, deezer_pick) {
        (Ok(wd_imgs), DeezerFetchResult::TransientError(dz_err)) if wd_imgs.is_empty() => {
            tracing::debug!(
                "Artist image lookup for '{trimmed}' found nothing on MusicBrainz and failed transiently on Deezer: {dz_err}"
            );
            Err(dz_err)
        }
        (Ok(wd_imgs), dz_pick) => Ok(combine_fetched_artist_images(wd_imgs, dz_pick)),
        (Err(mb_err), dz_pick) => {
            let dz_err_msg = match &dz_pick {
                DeezerFetchResult::TransientError(e) => Some(e.clone()),
                _ => None,
            };
            let imgs = combine_fetched_artist_images(Vec::new(), dz_pick);
            if !imgs.is_empty() {
                tracing::debug!(
                    "MusicBrainz+Wikidata lookup failed for '{trimmed}' ({mb_err}); keeping Deezer photos"
                );
                Ok(imgs)
            } else if let Some(dz_e) = dz_err_msg {
                tracing::debug!("Both MB ({mb_err}) and Deezer ({dz_e}) failed for '{trimmed}'");
                Err(mb_err)
            } else {
                Err(mb_err)
            }
        }
    }
}

/// Fetches the primary high-resolution artist image (convenience wrapper over `fetch_artist_images`).
pub fn fetch_artist_image(artist: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(fetch_artist_images(artist)?.into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_wikidata_and_deezer_xl_without_dropping_either() {
        let wd1 = b"wikidata-wide-1".to_vec();
        let wd2 = b"wikidata-wide-2".to_vec();
        let dz = b"deezer-xl-1900".to_vec();

        let combined = combine_fetched_artist_images(
            vec![wd1.clone(), wd2.clone(), dz.clone()],
            DeezerFetchResult::Xl(dz.clone()),
        );
        assert_eq!(combined, vec![dz.clone(), wd1.clone(), wd2.clone()]);

        // Big (500x500) is omitted when Wikidata already provided high-res images,
        // but kept when Wikidata had none.
        let big = b"deezer-big-500".to_vec();
        assert_eq!(
            combine_fetched_artist_images(vec![wd1.clone()], DeezerFetchResult::Big(big.clone())),
            vec![wd1]
        );
        assert_eq!(
            combine_fetched_artist_images(Vec::new(), DeezerFetchResult::Big(big.clone())),
            vec![big]
        );
    }
}

