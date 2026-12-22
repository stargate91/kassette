use crate::album_cards::AlbumCard;
use crate::audio_config::AudioChainConfig;
use crate::modals::PrefTab;
use crate::panes::{LayoutPresetKind, PaneKind};
use crate::shortcuts::{ShortcutAction, ShortcutCombo};
use rb_audio::OutputMode;
use rb_core::{PlaybackOrder, Playlist, Track, TrackId};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct CommandPaletteState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) just_opened: bool,
    pub(crate) cached_query: Option<String>,
    pub(crate) cached_results: Arc<Vec<PaletteItem>>,
}

impl CommandPaletteState {
    pub(crate) fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected_idx = 0;
            self.just_opened = true;
            self.cached_query = None;
        }
    }
}

#[derive(Clone)]
pub(crate) enum PaletteAction {
    Shortcut(ShortcutAction),
    ToggleGroupAlbums,
    RescanLibrary,
    SetPlaybackOrder(PlaybackOrder),
    SetOutputMode(OutputMode),
    ToggleEq,
    ToggleCrossfeed,
    ToggleLimiter,
    ToggleSkipSilence,
    ApplyLayoutPreset(LayoutPresetKind),
    FocusPane(PaneKind),
    OpenPrefs(PrefTab),
    SwitchPlaylist(usize),
    FilterAlbum { artist: String, album: String },
    PlayTrack(TrackId),
}

#[derive(Clone)]
pub(crate) struct PaletteItem {
    pub(crate) category: &'static str,
    pub(crate) label: String,
    pub(crate) hint: String,
    pub(crate) action: PaletteAction,
}

pub(crate) struct PaletteQueryInput<'a> {
    pub(crate) shortcuts: &'a BTreeMap<ShortcutAction, ShortcutCombo>,
    pub(crate) stop_after_current: bool,
    pub(crate) group_by_album: bool,
    pub(crate) audio_cfg: &'a AudioChainConfig,
    pub(crate) playlists: &'a [Playlist],
    pub(crate) album_cards: &'a [AlbumCard],
    pub(crate) tracks: &'a [Arc<Track>],
}

fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() && haystack.is_ascii() {
        let nb = needle_lower.as_bytes();
        if nb.len() > haystack.len() {
            return false;
        }
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn starts_with_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_ascii() && haystack.is_ascii() {
        let nb = needle_lower.as_bytes();
        return haystack.len() >= nb.len() && haystack.as_bytes()[..nb.len()].eq_ignore_ascii_case(nb);
    }
    haystack.to_lowercase().starts_with(needle_lower)
}

pub(crate) fn filter_palette_items(
    items: Vec<PaletteItem>,
    query: &str,
    limit: usize,
) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.into_iter().take(limit).collect();
    }
    let terms: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(i32, PaletteItem)> = items
        .into_iter()
        .filter_map(|item| {
            let all_match = terms.iter().all(|t| {
                contains_icase(&item.label, t)
                    || contains_icase(item.category, t)
                    || contains_icase(&item.hint, t)
            });
            if !all_match {
                return None;
            }
            let mut score = 0_i32;
            if starts_with_icase(&item.label, &q) {
                score += 100;
            } else if contains_icase(&item.label, &q) {
                score += 60;
            }
            for term in &terms {
                if item
                    .label
                    .split_whitespace()
                    .any(|w| starts_with_icase(w, term))
                {
                    score += 20;
                }
            }
            if matches!(item.category, "Action" | "DSP" | "Playlist") {
                score += 10;
            }
            Some((score, item))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
    scored.into_iter().take(limit).map(|(_, it)| it).collect()
}

pub(crate) fn build_palette_candidates(
    input: &PaletteQueryInput<'_>,
    query: &str,
) -> Vec<PaletteItem> {
    let hint_for = |act: ShortcutAction, fallback: &str| -> String {
        input
            .shortcuts
            .get(&act)
            .map(ShortcutCombo::display)
            .unwrap_or_else(|| fallback.to_string())
    };
    let mut items = vec![
        PaletteItem {
            category: "Action",
            label: "Play / Pause".into(),
            hint: hint_for(ShortcutAction::PlayPause, "Space"),
            action: PaletteAction::Shortcut(ShortcutAction::PlayPause),
        },
        PaletteItem {
            category: "Action",
            label: "Next Track".into(),
            hint: hint_for(ShortcutAction::NextTrack, "Ctrl+Right"),
            action: PaletteAction::Shortcut(ShortcutAction::NextTrack),
        },
        PaletteItem {
            category: "Action",
            label: "Previous Track".into(),
            hint: hint_for(ShortcutAction::PrevTrack, "Ctrl+Left"),
            action: PaletteAction::Shortcut(ShortcutAction::PrevTrack),
        },
        PaletteItem {
            category: "Action",
            label: "Stop Playback".into(),
            hint: hint_for(ShortcutAction::StopPlayback, "Ctrl+Shift+S"),
            action: PaletteAction::Shortcut(ShortcutAction::StopPlayback),
        },
        PaletteItem {
            category: "Action",
            label: if input.stop_after_current {
                "Disable Stop After Current"
            } else {
                "Enable Stop After Current"
            }
            .into(),
            hint: hint_for(ShortcutAction::StopAfterCurrent, "Ctrl+Q"),
            action: PaletteAction::Shortcut(ShortcutAction::StopAfterCurrent),
        },
        PaletteItem {
            category: "Action",
            label: "Toggle Mute".into(),
            hint: hint_for(ShortcutAction::ToggleMute, "M"),
            action: PaletteAction::Shortcut(ShortcutAction::ToggleMute),
        },
        PaletteItem {
            category: "Action",
            label: if input.group_by_album {
                "Disable Group Albums in Playlist"
            } else {
                "Enable Group Albums in Playlist"
            }
            .into(),
            hint: "Playlist".into(),
            action: PaletteAction::ToggleGroupAlbums,
        },
        PaletteItem {
            category: "Action",
            label: "New Manual Playlist".into(),
            hint: hint_for(ShortcutAction::NewPlaylist, "Ctrl+N"),
            action: PaletteAction::Shortcut(ShortcutAction::NewPlaylist),
        },
        PaletteItem {
            category: "Action",
            label: "Properties / Edit Tags".into(),
            hint: hint_for(ShortcutAction::EditTags, "Alt+Enter"),
            action: PaletteAction::Shortcut(ShortcutAction::EditTags),
        },
        PaletteItem {
            category: "Action",
            label: "Rescan Media Library".into(),
            hint: "Library".into(),
            action: PaletteAction::RescanLibrary,
        },
        PaletteItem {
            category: "DSP",
            label: if input.audio_cfg.eq_config.enabled {
                "Disable 10-Band Equalizer"
            } else {
                "Enable 10-Band Equalizer"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleEq,
        },
        PaletteItem {
            category: "DSP",
            label: if input.audio_cfg.crossfeed.enabled {
                "Disable BS2B Crossfeed"
            } else {
                "Enable BS2B Crossfeed"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleCrossfeed,
        },
        PaletteItem {
            category: "DSP",
            label: if input.audio_cfg.limiter_enabled {
                "Disable Soft Peak Limiter"
            } else {
                "Enable Soft Peak Limiter"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleLimiter,
        },
        PaletteItem {
            category: "DSP",
            label: if input.audio_cfg.skip_silence.enabled {
                "Disable Skip Silence"
            } else {
                "Enable Skip Silence"
            }
            .into(),
            hint: "DSP".into(),
            action: PaletteAction::ToggleSkipSilence,
        },
        PaletteItem {
            category: "Output",
            label: "Output Mode: Shared (Mixer)".into(),
            hint: "Audio".into(),
            action: PaletteAction::SetOutputMode(OutputMode::Shared),
        },
        PaletteItem {
            category: "Output",
            label: "Output Mode: WASAPI Exclusive (Bit-Perfect)".into(),
            hint: "Audio".into(),
            action: PaletteAction::SetOutputMode(OutputMode::WasapiExclusive),
        },
    ];

    for preset in LayoutPresetKind::ALL {
        items.push(PaletteItem {
            category: "Layout",
            label: format!("Layout Preset: {}", preset.label()),
            hint: "View".into(),
            action: PaletteAction::ApplyLayoutPreset(preset),
        });
    }

    for ord in PlaybackOrder::ALL {
        items.push(PaletteItem {
            category: "Order",
            label: format!("Playback Order: {}", ord.label()),
            hint: "Playback".into(),
            action: PaletteAction::SetPlaybackOrder(ord),
        });
    }

    for kind in PaneKind::ALL {
        items.push(PaletteItem {
            category: "Panel",
            label: format!("Focus / Open Panel: {}", kind.label()),
            hint: "View".into(),
            action: PaletteAction::FocusPane(kind),
        });
    }

    for (tab, name) in [
        (PrefTab::Playback, "Playback & Output"),
        (PrefTab::Equalizer, "Equalizer (DSP)"),
        (PrefTab::Columns, "Playlist Columns"),
        (PrefTab::Appearance, "Appearance"),
        (PrefTab::Shortcuts, "Shortcuts"),
        (PrefTab::Library, "Media Library"),
    ] {
        items.push(PaletteItem {
            category: "Prefs",
            label: format!("Preferences: {name}"),
            hint: "Settings".into(),
            action: PaletteAction::OpenPrefs(tab),
        });
    }

    for (idx, pl) in input.playlists.iter().enumerate() {
        items.push(PaletteItem {
            category: "Playlist",
            label: format!("Switch to Playlist: {}", pl.name),
            hint: format!("{} tracks", pl.tracks.len()),
            action: PaletteAction::SwitchPlaylist(idx),
        });
    }

    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        let mut album_hits = 0usize;
        for card in input.album_cards {
            if card.album_lower.contains(&q) || card.artist_lower.contains(&q) {
                items.push(PaletteItem {
                    category: "Album",
                    label: format!("{} — {}", card.artist, card.album),
                    hint: format!("{} tracks", card.track_ids.len()),
                    action: PaletteAction::FilterAlbum {
                        artist: card.artist.clone(),
                        album: card.album.clone(),
                    },
                });
                album_hits += 1;
                if album_hits >= 15 {
                    break;
                }
            }
        }
    }

    if q.len() >= 2 {
        let mut best_tracks: Vec<(i32, usize, String, String)> = Vec::with_capacity(16);
        let mut title_buf = String::with_capacity(64);
        let mut artist_buf = String::with_capacity(64);
        for (idx, t) in input.tracks.iter().enumerate() {
            if !t.in_library {
                continue;
            }
            title_buf.clear();
            rb_titlefmt::resolve_field_into("title", t, &mut title_buf);
            artist_buf.clear();
            rb_titlefmt::resolve_field_into("artist", t, &mut artist_buf);
            let title_prefix = starts_with_icase(&title_buf, &q);
            let artist_prefix = starts_with_icase(&artist_buf, &q);
            let title_hit = title_prefix || contains_icase(&title_buf, &q);
            let artist_hit = artist_prefix || contains_icase(&artist_buf, &q);
            if !title_hit && !artist_hit {
                continue;
            }
            let score = if title_prefix {
                100
            } else if artist_prefix {
                80
            } else if title_hit {
                60
            } else {
                40
            };
            if best_tracks.len() < 15 {
                let label = if artist_buf.is_empty() {
                    title_buf.clone()
                } else {
                    format!("{artist_buf} — {title_buf}")
                };
                best_tracks.push((score, idx, label, t.audio.codec.clone()));
            } else if let Some((min_pos, &(min_score, _, _, _))) = best_tracks
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.0)
                && score > min_score
            {
                let label = if artist_buf.is_empty() {
                    title_buf.clone()
                } else {
                    format!("{artist_buf} — {title_buf}")
                };
                best_tracks[min_pos] = (score, idx, label, t.audio.codec.clone());
            }
        }
        for (_, idx, label, hint) in best_tracks {
            items.push(PaletteItem {
                category: "Track",
                label,
                hint,
                action: PaletteAction::PlayTrack(input.tracks[idx].id),
            });
        }
    }

    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_palette_ranks_prefix_matches_first() {
        let items = vec![
            PaletteItem {
                category: "Action",
                label: "Disable Equalizer".into(),
                hint: "DSP".into(),
                action: PaletteAction::ToggleEq,
            },
            PaletteItem {
                category: "DSP",
                label: "Equalizer Settings".into(),
                hint: "Settings".into(),
                action: PaletteAction::OpenPrefs(PrefTab::Equalizer),
            },
        ];
        let res = filter_palette_items(items, "equalizer", 10);
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].label, "Equalizer Settings");
    }
}

