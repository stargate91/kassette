use crate::SondeApp;
use crate::artwork_cache::CoverSelectionState;
use crate::i18n::t;
use crate::jobs::{spawn_load_properties_artwork, spawn_load_properties_tags};
use crate::tag_draft::TagEditDraft;
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_core::{Track, TrackId};
use rb_library::cover_art::PictureSlot;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_AUTO_DISK_TAG_REFRESH_TRACKS: usize = 256;

#[derive(Clone, Default)]
pub(crate) enum SlotUiStatus {
    #[default]
    Loading,
    Absent,
    Multiple {
        file_count: usize,
    },
    Present {
        texture: Option<egui::TextureHandle>,
        width: u32,
        height: u32,
        byte_len: usize,
        format_label: String,
        is_embedded: bool,
    },
}

#[derive(Clone, Default)]
pub(crate) struct PropertiesArtworkState {
    pub(crate) target_ids: Vec<TrackId>,
    pub(crate) gen_id: u64,
    pub(crate) loading: bool,
    pub(crate) slots: [SlotUiStatus; 5],
    pub(crate) cancel: Option<Arc<AtomicBool>>,
}

impl PropertiesArtworkState {
    const fn slot_index(slot: PictureSlot) -> usize {
        match slot {
            PictureSlot::FrontCover => 0,
            PictureSlot::BackCover => 1,
            PictureSlot::Artist => 2,
            PictureSlot::Disc => 3,
            PictureSlot::Icon => 4,
        }
    }

    pub(crate) fn slot(&self, slot: PictureSlot) -> &SlotUiStatus {
        &self.slots[Self::slot_index(slot)]
    }

    pub(crate) fn slot_mut(&mut self, slot: PictureSlot) -> &mut SlotUiStatus {
        &mut self.slots[Self::slot_index(slot)]
    }

    fn cancel_in_flight(&mut self) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.cancel_in_flight();
        self.target_ids.clear();
    }

    pub(crate) fn clear(&mut self) {
        self.cancel_in_flight();
        self.target_ids.clear();
        self.loading = false;
        self.slots = Default::default();
    }

    pub(crate) fn begin_load(&mut self, target_ids: &[TrackId]) -> (u64, Arc<AtomicBool>) {
        self.cancel_in_flight();
        self.target_ids = target_ids.to_vec();
        self.gen_id = self.gen_id.wrapping_add(1).max(1);
        self.loading = true;
        self.slots = Default::default();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Arc::clone(&cancel));
        (self.gen_id, cancel)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PropertiesTab {
    #[default]
    Metadata,
    Details,
    ReplayGain,
    Artwork,
}

impl PropertiesTab {
    pub(super) const ALL: [Self; 4] = [
        Self::Metadata,
        Self::Details,
        Self::ReplayGain,
        Self::Artwork,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Metadata => t("modals.properties.tab_metadata"),
            Self::Details => t("modals.properties.tab_details"),
            Self::ReplayGain => t("modals.properties.tab_replaygain"),
            Self::Artwork => t("modals.properties.tab_artwork"),
        }
    }
}

#[derive(Clone)]
pub(crate) struct PropertiesSummaryCache {
    pub(super) target_ids: Vec<TrackId>,
    pub(super) metadata_rev: u64,
    pub(super) artwork_rev: u64,
    pub(super) fields_sig: (usize, usize),
    pub(super) label_w: f32,
    pub(super) cover_state: CoverSelectionState,
    pub(super) total_ms: u64,
    pub(super) common_rating: Option<u8>,
    pub(super) total_bytes: u64,
}

impl PropertiesSummaryCache {
    pub(super) fn compute<'a, I>(
        target_ids: &[TrackId],
        tracks: I,
        metadata_rev: u64,
        artwork_rev: u64,
        fields_sig: (usize, usize),
        label_w: f32,
        cover_state: CoverSelectionState,
    ) -> Self
    where
        I: IntoIterator<Item = &'a Track>,
    {
        let mut total_ms = 0_u64;
        let mut total_bytes = 0_u64;
        let mut first_rating: Option<Option<u8>> = None;
        let mut rating_matches = true;
        for t in tracks {
            total_ms = total_ms.saturating_add(t.effective_duration_ms());
            total_bytes = total_bytes.saturating_add(t.file_size);
            match first_rating {
                None => first_rating = Some(t.rating),
                Some(r) if t.rating != r => rating_matches = false,
                _ => {}
            }
        }
        Self {
            target_ids: target_ids.to_vec(),
            metadata_rev,
            artwork_rev,
            fields_sig,
            label_w,
            cover_state,
            total_ms,
            common_rating: rating_matches.then_some(first_rating.flatten()).flatten(),
            total_bytes,
        }
    }
}

pub(super) struct PropertiesSelectionFlags {
    pub(super) editing_other: bool,
    pub(super) is_dirty: bool,
    pub(super) any_stream: bool,
    pub(super) any_clip: bool,
    pub(super) any_youtube: bool,
}

/// Synchronizes the tag draft, background full-tag/artwork loaders, and selection summary cache
/// before rendering the Properties dialog body.
pub(super) fn sync_properties_session(
    app: &mut SondeApp,
    target_ids: &[TrackId],
    tokens: &ThemeTokens,
    ui: &egui::Ui,
) -> (PropertiesSelectionFlags, PropertiesSummaryCache) {
    let is_dirty = app.tag_draft.as_ref().is_some_and(|d| d.dirty);
    if app.tag_draft.is_none()
        || (!is_dirty
            && app
                .tag_draft
                .as_ref()
                .is_some_and(|d| d.track_ids != target_ids))
    {
        let target_tracks: Vec<Track> = target_ids
            .iter()
            .filter_map(|&tid| app.get_track(tid).cloned())
            .collect();
        app.tag_draft = Some(TagEditDraft::from_tracks(&target_tracks));
    }

    let editing_other = app
        .tag_draft
        .as_ref()
        .is_some_and(|d| d.dirty && d.track_ids != target_ids);

    let (any_stream, any_clip, any_youtube) =
        target_ids
            .iter()
            .fold((false, false, false), |(st, cl, yt), tid| {
                if let Some(t) = app.get_track(*tid) {
                    let is_st = t.is_stream();
                    let is_yt =
                        is_st && rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy());
                    let is_cl = is_st || rb_library::metadata::is_video_file(&t.path);
                    (st || is_st, cl || is_cl, yt || is_yt)
                } else {
                    (st, cl, yt)
                }
            });

    if app.modals.properties_tags_target_ids != target_ids {
        app.modals.cancel_properties_tags();
        app.modals.properties_tags_target_ids = target_ids.to_vec();
        app.modals.properties_tags_gen_id =
            app.modals.properties_tags_gen_id.wrapping_add(1).max(1);
        if target_ids.len() <= MAX_AUTO_DISK_TAG_REFRESH_TRACKS {
            let tracks: Vec<Track> = target_ids
                .iter()
                .filter_map(|&tid| app.get_track(tid).cloned())
                .collect();
            if tracks
                .iter()
                .any(|t| !t.is_stream() && t.subsong_index.is_none())
            {
                let cancel = Arc::new(AtomicBool::new(false));
                app.modals.properties_tags_cancel = Some(Arc::clone(&cancel));
                spawn_load_properties_tags(
                    app.modals.properties_tags_gen_id,
                    tracks,
                    cancel,
                    app.bg_tx.clone(),
                );
            }
        }
    }
    if app.modals.properties_tab == PropertiesTab::Artwork
        && app.modals.properties_artwork.target_ids != target_ids
    {
        let (gen_id, cancel) = app.modals.properties_artwork.begin_load(target_ids);
        let tracks: Vec<Track> = target_ids
            .iter()
            .filter_map(|&tid| app.get_track(tid).cloned())
            .collect();
        spawn_load_properties_artwork(gen_id, tracks, cancel, app.bg_tx.clone());
    }

    let summary = ensure_properties_summary(app, target_ids, tokens, ui);
    (
        PropertiesSelectionFlags {
            editing_other,
            is_dirty,
            any_stream,
            any_clip,
            any_youtube,
        },
        summary,
    )
}

fn ensure_properties_summary(
    app: &mut SondeApp,
    target_ids: &[TrackId],
    tokens: &ThemeTokens,
    ui: &egui::Ui,
) -> PropertiesSummaryCache {
    let meta_rev = app.catalog.metadata_rev();
    let art_rev = app.artwork_cache.borrow().loaded_rev();
    let fields_sig = app
        .tag_draft
        .as_ref()
        .map(|d| (d.fields.len(), d.fields.iter().filter(|f| !f.removed).count()))
        .unwrap_or((0, 0));

    let summary_hit = app.caches.properties.as_ref().is_some_and(|c| {
        c.metadata_rev == meta_rev
            && c.artwork_rev == art_rev
            && c.fields_sig == fields_sig
            && c.target_ids == target_ids
    });
    if !summary_hit {
        let label_w = if let Some(ref draft) = app.tag_draft {
            let body_font = egui::TextStyle::Body.resolve(ui.style());
            draft
                .fields
                .iter()
                .filter(|e| !e.removed)
                .map(|e| {
                    let lbl = if e.is_custom {
                        format!("<{}>", e.label)
                    } else {
                        e.label.clone()
                    };
                    ui.painter()
                        .layout_no_wrap(lbl, body_font.clone(), tokens.text_primary)
                        .size()
                        .x
                })
                .fold(96.0_f32, f32::max)
                .clamp(96.0, 160.0)
        } else {
            96.0
        };
        let cover_state = {
            let mut cache = app.artwork_cache.borrow_mut();
            cache.inspect_selection_cover(target_ids.iter().filter_map(|&tid| app.get_track(tid)))
        };
        let computed = PropertiesSummaryCache::compute(
            target_ids,
            target_ids.iter().filter_map(|&tid| app.get_track(tid)),
            meta_rev,
            art_rev,
            fields_sig,
            label_w,
            cover_state,
        );
        app.caches.properties = Some(computed);
    }
    app.caches.properties.clone().expect("populated")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    fn sample_track(id: i64, duration_ms: u64, file_size: u64, rating: Option<u8>) -> Track {
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn properties_artwork_state_maps_all_five_slots_distinctly() {
        let mut state = PropertiesArtworkState::default();
        assert_eq!(state.gen_id, 0);
        let (gen_id, cancel1) = state.begin_load(&[TrackId(1), TrackId(2)]);
        assert_eq!(gen_id, 1);
        assert!(!cancel1.load(Ordering::Relaxed));
        assert!(state.loading);
        assert!(matches!(state.slot(PictureSlot::FrontCover), SlotUiStatus::Loading));

        *state.slot_mut(PictureSlot::BackCover) = SlotUiStatus::Multiple { file_count: 2 };
        *state.slot_mut(PictureSlot::Artist) = SlotUiStatus::Absent;
        *state.slot_mut(PictureSlot::Disc) = SlotUiStatus::Present {
            texture: None,
            width: 500,
            height: 500,
            byte_len: 40_960,
            format_label: "PNG".into(),
            is_embedded: true,
        };
        *state.slot_mut(PictureSlot::Icon) = SlotUiStatus::Absent;

        assert!(matches!(state.slot(PictureSlot::BackCover), SlotUiStatus::Multiple { file_count: 2 }));
        assert!(matches!(state.slot(PictureSlot::Artist), SlotUiStatus::Absent));
        assert!(matches!(
            state.slot(PictureSlot::Disc),
            SlotUiStatus::Present { width: 500, byte_len: 40_960, .. }
        ));
        assert!(matches!(state.slot(PictureSlot::Icon), SlotUiStatus::Absent));

        state.invalidate();
        assert!(cancel1.load(Ordering::Relaxed));
        assert!(state.target_ids.is_empty());
        let (_gen2, cancel2) = state.begin_load(&[TrackId(3)]);
        assert!(!cancel2.load(Ordering::Relaxed));
        state.clear();
        assert!(cancel2.load(Ordering::Relaxed));
        assert!(!state.loading);
    }

    #[test]
    fn summary_compute_aggregates_totals_and_common_rating() {
        let t1 = sample_track(1, 120_000, 10_000, Some(4));
        let t2 = sample_track(2, 180_000, 20_000, Some(4));
        let t3 = sample_track(3, 60_000, 5_000, Some(2));

        let same = PropertiesSummaryCache::compute(
            &[TrackId(1), TrackId(2)],
            [&t1, &t2],
            1,
            1,
            (5, 5),
            110.0,
            CoverSelectionState::Single(None),
        );
        assert_eq!(same.total_ms, 300_000);
        assert_eq!(same.total_bytes, 30_000);
        assert_eq!(same.common_rating, Some(4));

        let mixed = PropertiesSummaryCache::compute(
            &[TrackId(1), TrackId(3)],
            [&t1, &t3],
            1,
            1,
            (5, 5),
            110.0,
            CoverSelectionState::Single(None),
        );
        assert_eq!(mixed.total_ms, 180_000);
        assert_eq!(mixed.total_bytes, 15_000);
        assert_eq!(mixed.common_rating, None);
    }
}

