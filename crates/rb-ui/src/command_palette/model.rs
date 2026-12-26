use crate::album_cards::AlbumCard;
use crate::audio_config::AudioChainConfig;
use crate::i18n::{playback_order_label, t, tf};
use crate::library_catalog::{contains_icase, starts_with_icase};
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteCategory {
    Action,
    Dsp,
    Output,
    Layout,
    Order,
    Panel,
    Prefs,
    Playlist,
    Album,
    Track,
}

impl PaletteCategory {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Action => t("palette.cat_action"),
            Self::Dsp => t("palette.cat_dsp"),
            Self::Output => t("palette.cat_output"),
            Self::Layout => t("palette.cat_layout"),
            Self::Order => t("palette.cat_order"),
            Self::Panel => t("palette.cat_panel"),
            Self::Prefs => t("palette.cat_prefs"),
            Self::Playlist => t("palette.cat_playlist"),
            Self::Album => t("palette.cat_album"),
            Self::Track => t("palette.cat_track"),
        }
    }

    pub(crate) fn is_priority(self) -> bool {
        matches!(self, Self::Action | Self::Dsp | Self::Playlist)
    }
}

#[derive(Clone)]
pub(crate) struct PaletteItem {
    pub(crate) category: PaletteCategory,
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
                    || contains_icase(item.category.label(), t)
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
            if item.category.is_priority() {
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
            category: PaletteCategory::Action,
            label: t("palette.play_pause").into(),
            hint: hint_for(ShortcutAction::PlayPause, "Space"),
            action: PaletteAction::Shortcut(ShortcutAction::PlayPause),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.next_track").into(),
            hint: hint_for(ShortcutAction::NextTrack, "Ctrl+Right"),
            action: PaletteAction::Shortcut(ShortcutAction::NextTrack),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.prev_track").into(),
            hint: hint_for(ShortcutAction::PrevTrack, "Ctrl+Left"),
            action: PaletteAction::Shortcut(ShortcutAction::PrevTrack),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.stop_playback").into(),
            hint: hint_for(ShortcutAction::StopPlayback, "Ctrl+Shift+S"),
            action: PaletteAction::Shortcut(ShortcutAction::StopPlayback),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: if input.stop_after_current {
                t("palette.disable_stop_after")
            } else {
                t("palette.enable_stop_after")
            }
            .into(),
            hint: hint_for(ShortcutAction::StopAfterCurrent, "Ctrl+Q"),
            action: PaletteAction::Shortcut(ShortcutAction::StopAfterCurrent),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.toggle_mute").into(),
            hint: hint_for(ShortcutAction::ToggleMute, "M"),
            action: PaletteAction::Shortcut(ShortcutAction::ToggleMute),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: if input.group_by_album {
                t("palette.disable_group_albums")
            } else {
                t("palette.enable_group_albums")
            }
            .into(),
            hint: t("palette.hint_playlist").into(),
            action: PaletteAction::ToggleGroupAlbums,
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.new_manual_playlist").into(),
            hint: hint_for(ShortcutAction::NewPlaylist, "Ctrl+N"),
            action: PaletteAction::Shortcut(ShortcutAction::NewPlaylist),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.properties_edit_tags").into(),
            hint: hint_for(ShortcutAction::EditTags, "Alt+Enter"),
            action: PaletteAction::Shortcut(ShortcutAction::EditTags),
        },
        PaletteItem {
            category: PaletteCategory::Action,
            label: t("palette.rescan_library").into(),
            hint: t("palette.hint_library").into(),
            action: PaletteAction::RescanLibrary,
        },
        PaletteItem {
            category: PaletteCategory::Dsp,
            label: if input.audio_cfg.eq_config.enabled {
                t("palette.disable_eq")
            } else {
                t("palette.enable_eq")
            }
            .into(),
            hint: t("palette.hint_dsp").into(),
            action: PaletteAction::ToggleEq,
        },
        PaletteItem {
            category: PaletteCategory::Dsp,
            label: if input.audio_cfg.crossfeed.enabled {
                t("palette.disable_crossfeed")
            } else {
                t("palette.enable_crossfeed")
            }
            .into(),
            hint: t("palette.hint_dsp").into(),
            action: PaletteAction::ToggleCrossfeed,
        },
        PaletteItem {
            category: PaletteCategory::Dsp,
            label: if input.audio_cfg.limiter_enabled {
                t("palette.disable_limiter")
            } else {
                t("palette.enable_limiter")
            }
            .into(),
            hint: t("palette.hint_dsp").into(),
            action: PaletteAction::ToggleLimiter,
        },
        PaletteItem {
            category: PaletteCategory::Dsp,
            label: if input.audio_cfg.skip_silence.enabled {
                t("palette.disable_skip_silence")
            } else {
                t("palette.enable_skip_silence")
            }
            .into(),
            hint: t("palette.hint_dsp").into(),
            action: PaletteAction::ToggleSkipSilence,
        },
        PaletteItem {
            category: PaletteCategory::Output,
            label: t("palette.output_shared").into(),
            hint: t("palette.hint_audio").into(),
            action: PaletteAction::SetOutputMode(OutputMode::Shared),
        },
        PaletteItem {
            category: PaletteCategory::Output,
            label: t("palette.output_wasapi").into(),
            hint: t("palette.hint_audio").into(),
            action: PaletteAction::SetOutputMode(OutputMode::WasapiExclusive),
        },
    ];

    for preset in LayoutPresetKind::ALL {
        items.push(PaletteItem {
            category: PaletteCategory::Layout,
            label: tf("palette.layout_preset", &[("name", preset.label())]),
            hint: t("palette.hint_view").into(),
            action: PaletteAction::ApplyLayoutPreset(preset),
        });
    }

    for ord in PlaybackOrder::ALL {
        items.push(PaletteItem {
            category: PaletteCategory::Order,
            label: tf("palette.playback_order", &[("name", playback_order_label(ord))]),
            hint: t("palette.hint_playback").into(),
            action: PaletteAction::SetPlaybackOrder(ord),
        });
    }

    for kind in PaneKind::ALL {
        items.push(PaletteItem {
            category: PaletteCategory::Panel,
            label: tf("palette.focus_panel", &[("name", kind.label())]),
            hint: t("palette.hint_view").into(),
            action: PaletteAction::FocusPane(kind),
        });
    }

    for (tab, key) in [
        (PrefTab::Appearance, "prefs.tree_theme_interface"),
        (PrefTab::Backdrop, "prefs.tree_backdrop_art"),
        (PrefTab::Columns, "prefs.tree_playlist_view"),
        (PrefTab::Shortcuts, "prefs.tree_shortcuts"),
        (PrefTab::Library, "prefs.tree_library"),
        (PrefTab::Playback, "prefs.tree_playback"),
        (PrefTab::Equalizer, "prefs.tree_dsp_manager"),
        (PrefTab::Output, "prefs.tree_output"),
        (PrefTab::AcoustId, "prefs.tree_acoustid"),
        (PrefTab::Lastfm, "prefs.tree_lastfm"),
        (PrefTab::Ytdlp, "prefs.tree_ytdlp"),
        (PrefTab::ExternalTools, "prefs.tree_external_tools"),
    ] {
        items.push(PaletteItem {
            category: PaletteCategory::Prefs,
            label: tf("palette.open_prefs", &[("name", t(key))]),
            hint: t("palette.hint_settings").into(),
            action: PaletteAction::OpenPrefs(tab),
        });
    }

    for (idx, pl) in input.playlists.iter().enumerate() {
        let count_s = pl.tracks.len().to_string();
        items.push(PaletteItem {
            category: PaletteCategory::Playlist,
            label: tf("palette.switch_playlist", &[("name", &pl.name)]),
            hint: tf("palette.tracks_count", &[("count", &count_s)]),
            action: PaletteAction::SwitchPlaylist(idx),
        });
    }

    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        let mut album_hits = 0usize;
        for card in input.album_cards {
            if card.album_lower.contains(&q) || card.artist_lower.contains(&q) {
                let count_s = card.track_ids.len().to_string();
                items.push(PaletteItem {
                    category: PaletteCategory::Album,
                    label: format!("{} — {}", card.artist, card.album),
                    hint: tf("palette.tracks_count", &[("count", &count_s)]),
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
                category: PaletteCategory::Track,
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
                category: PaletteCategory::Action,
                label: "Disable Equalizer".into(),
                hint: "DSP".into(),
                action: PaletteAction::ToggleEq,
            },
            PaletteItem {
                category: PaletteCategory::Dsp,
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

