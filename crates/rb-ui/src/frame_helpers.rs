use crate::KassetteApp;
use crate::file_dialogs::{FileDialogTarget, spawn_import_autoeq, spawn_pick_files, spawn_pick_folder};
use crate::jobs::{self, DbWriteMsg};
use crate::mini_deck::compute_restored_window_rect;
use crate::modals::show_preferences_window;
use crate::panes::{self, active_visualizer_panes};
use crate::state::compile_columns;
use crate::theme::{ThemeTokens, WorkspaceBackdropMode, apply_theme};
use eframe::egui;
use egui::RichText;
use std::time::Duration;
use tracing::{error, warn};

impl KassetteApp {
    pub(crate) fn clamp_startup_window(&mut self, ctx: &egui::Context) {
        if self.mini_deck.startup_window_clamped || self.mini_deck.active {
            return;
        }
        let (outer, mon, is_max) = ctx.input(|i| {
            (
                i.viewport().outer_rect,
                i.viewport().monitor_size,
                i.viewport().maximized.unwrap_or(false),
            )
        });
        if let (Some(out), Some(mon)) = (outer, mon) {
            self.mini_deck.startup_window_clamped = true;
            if !is_max && (out.right() > mon.x || out.bottom() > mon.y) {
                let (clamped_size, clamped_pos) =
                    compute_restored_window_rect(Some(out.size()), None, Some(out.min), Some(mon));
                if clamped_size != out.size() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(clamped_size));
                }
                if let Some(pos) = clamped_pos
                    && pos != out.min
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                }
            }
        }
    }

    pub(crate) fn sync_spectrum_and_reactive_glow(
        &mut self,
        is_playing: bool,
        effective_accent: [u8; 3],
    ) -> (bool, bool, bool, f32, egui::Color32) {
        let reactive_active = self.theme.audio_reactive_glow
            || (self.theme.audio_reactive_backdrop
                && self.theme.background_mode != WorkspaceBackdropMode::None);
        let (has_spec, has_vu) = if !self.window_hidden && !self.mini_deck.active {
            active_visualizer_panes(&self.tree)
        } else {
            (false, false)
        };
        let needs_spectrum =
            !self.window_hidden && (has_spec || (!self.mini_deck.active && reactive_active));
        let needs_scope = !self.window_hidden
            && !self.mini_deck.active
            && has_vu
            && self.visualizers.vu_meter_style == crate::visualizers::VuMeterStyle::DigitalAndScope;
        self.audio.metrics.set_spectrum_active(needs_spectrum);
        self.audio.metrics.set_scope_active(needs_scope);

        self.visualizers.sync_spectrum(
            &self.audio.metrics,
            is_playing,
            needs_spectrum,
            self.mini_deck.active,
        );

        let bass_glow = if self.theme.audio_reactive_glow {
            self.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };
        let bass_backdrop = if self.theme.audio_reactive_backdrop {
            self.visualizers.spectrum_visual.bass_energy
        } else {
            0.0
        };

        let boost = bass_glow * 0.25;
        let mix = |c: u8| {
            ((c as f32) + (255.0 - c as f32) * boost)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        let alpha = (75.0 + bass_glow * 155.0).round().clamp(75.0, 230.0) as u8;
        let border_col = egui::Color32::from_rgba_unmultiplied(
            mix(effective_accent[0]),
            mix(effective_accent[1]),
            mix(effective_accent[2]),
            alpha,
        );

        (has_spec, has_vu, reactive_active, bass_backdrop, border_col)
    }

    pub(crate) fn draw_dnd_tooltip_overlay(&self, ctx: &egui::Context, tokens: &ThemeTokens) {
        if let Some(payload) = egui::DragAndDrop::payload::<panes::DragTracksPayload>(ctx)
            && let Some(pos) = ctx.pointer_latest_pos()
        {
            egui::Area::new(egui::Id::unique("kassette_dnd_preview"))
                .fixed_pos(pos + egui::vec2(12.0, 12.0))
                .constrain_to(ctx.content_rect().shrink(4.0))
                .interactable(false)
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(tokens.bg_elevated)
                        .stroke(egui::Stroke::new(1.2, tokens.accent))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "+ {} ({} track(s))",
                                    payload.label,
                                    payload.track_ids.len()
                                ))
                                .small()
                                .strong()
                                .color(tokens.accent),
                            );
                            if payload.source_playlist_idx == Some(self.playlist.active_idx)
                                && !self.manual_reorder_allowed()
                            {
                                let reason = if self.playlist.sort_col.is_some() {
                                    "Sorted by column — click header again to clear sort"
                                } else if self.playlist.group_by_album {
                                    "Grouped by album — ungroup to reorder tracks"
                                } else if !self.playlist.search_query.trim().is_empty()
                                    || self.has_library_browse_filter()
                                {
                                    "Filtered view — clear filter to reorder tracks"
                                } else {
                                    "Autoplaylist cannot be manually reordered"
                                };
                                ui.label(RichText::new(reason).small().color(tokens.text_muted));
                            }
                        });
                });
        }
    }

    pub(crate) fn process_preferences_window(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let prev_sort_col = if self.modals.prefs.open {
            self.playlist.sort_col.and_then(|(idx, asc)| {
                self.columns
                    .get(idx)
                    .map(|c| (c.title.clone(), c.pattern.clone(), asc))
            })
        } else {
            None
        };
        self.ensure_album_cards();
        let artist_art_dir = self.effective_artist_art_folder();
        let total_artists = self.catalog.cached_artist_cards.len();
        let with_art = if total_artists > 0 {
            self.catalog
                .cached_artist_cards
                .iter()
                .filter(|c| self.artist_art.index.get(&c.artist).is_some())
                .count()
        } else {
            self.artist_art.index.len()
        };
        let pref_actions = show_preferences_window(
            ctx,
            &mut self.modals.prefs,
            &mut self.audio_cfg,
            &mut self.playback,
            &mut self.columns,
            &mut self.theme,
            &mut self.shortcuts,
            &self.catalog.roots,
            &artist_art_dir,
            (with_art, total_artists),
            &mut self.lastfm,
            &self.lastfm_status,
            &mut self.acoustid,
            tokens,
        );
        self.audio_cfg.apply_pref_actions(&pref_actions, &self.audio);
        if pref_actions.refresh_devices {
            jobs::spawn_list_output_devices(self.bg_tx.clone());
        }
        if pref_actions.columns_changed {
            self.playlist.sort_col = prev_sort_col.and_then(|(t, p, asc)| {
                self.columns
                    .iter()
                    .position(|c| c.title == t && c.pattern == p)
                    .map(|idx| (idx, asc))
            });
            self.compiled_cols = compile_columns(&self.columns);
            self.catalog.clear_cell_caches();
            if let Some(tid) = self.playlist_table_id {
                panes::playlist::sync_playlist_table_state(ctx, tid, &self.columns);
            }
        }
        if pref_actions.theme_changed {
            let eff = self.resolved_effective_accent();
            self.last_effective_accent = eff;
            self.active_tokens = apply_theme(ctx, &self.theme, Some(eff));
            self.rebuild_display_rows();
        }
        if pref_actions.import_autoeq {
            spawn_import_autoeq(self.bg_tx.clone());
        }
        if pref_actions.pick_add_root {
            spawn_pick_folder(FileDialogTarget::AddLibraryRoot, self.bg_tx.clone());
        }
        if pref_actions.pick_background_image {
            spawn_pick_files(
                FileDialogTarget::PickBackgroundImage,
                Some(("Images", &["png", "jpg", "jpeg", "webp"])),
                self.bg_tx.clone(),
            );
        }
        if pref_actions.pick_artist_art_folder {
            spawn_pick_folder(FileDialogTarget::PickArtistArtFolder, self.bg_tx.clone());
        }
        if pref_actions.open_artist_art_folder {
            self.open_artist_art_folder_in_os();
        }
        if let Some(r) = pref_actions.remove_root {
            self.catalog.roots.retain(|root| root != &r);
            self.catalog.demote_outside_roots();
            let dispatched = if let Some(ref tx) = self.db_writer_tx {
                match tx.send(DbWriteMsg::RemoveLibraryRoot {
                    root: r.clone(),
                    remaining_roots: self.catalog.roots.clone(),
                }) {
                    Ok(()) => true,
                    Err(e) => {
                        error!(
                            "DB writer channel disconnected while removing root {}: {e}; executing synchronously",
                            r.display()
                        );
                        false
                    }
                }
            } else {
                false
            };
            if !dispatched {
                if let Err(e) = self.db.remove_root(&r) {
                    warn!("Failed to remove root {}: {e}", r.display());
                    self.log(format!("DB error removing root {}: {e}", r.display()));
                }
                if let Err(e) = self.db.demote_tracks_outside_roots(&self.catalog.roots) {
                    warn!("Failed to update library membership after root removal: {e}");
                }
            }
            self.catalog.rebuild_track_index();
            self.refresh_autoplaylists();
            self.rebuild_visible_rows();
        }
        if pref_actions.rescan_now {
            self.trigger_rescan(Vec::new());
        }
        if pref_actions.lastfm_cfg_changed
            && let Some(ref tx) = self.scrobble_tx
        {
            let _ = tx.send(crate::jobs::ScrobbleCmd::UpdateConfig(self.lastfm.clone()));
        }
        if pref_actions.lastfm_start_auth
            && let Some((api_key, api_secret)) = self.lastfm.resolve_api_pair()
            && let Some(ref tx) = self.scrobble_tx
        {
            self.lastfm_status.auth_in_progress = true;
            self.lastfm_status.last_error = None;
            let _ = tx.send(crate::jobs::ScrobbleCmd::StartAuth {
                api_key,
                api_secret,
            });
        }
        if pref_actions.lastfm_poll_auth
            && let Some(ref tx) = self.scrobble_tx
        {
            let _ = tx.send(crate::jobs::ScrobbleCmd::PollAuthOnce);
        }
        if pref_actions.lastfm_cancel_auth
            && let Some(ref tx) = self.scrobble_tx
        {
            self.lastfm_status.auth_in_progress = false;
            self.lastfm_status.auth_pending_url = None;
            let _ = tx.send(crate::jobs::ScrobbleCmd::CancelAuth);
        }
        if pref_actions.lastfm_flush_now
            && let Some(ref tx) = self.scrobble_tx
        {
            let _ = tx.send(crate::jobs::ScrobbleCmd::FlushNow);
        }
        if pref_actions.pick_fpcalc_binary {
            #[cfg(target_os = "windows")]
            let filter = Some(("Executable", &["exe"][..]));
            #[cfg(not(target_os = "windows"))]
            let filter = None;
            spawn_pick_files(FileDialogTarget::PickFpcalcBinary, filter, self.bg_tx.clone());
        }
        if pref_actions.identify_unlinked_library {
            let linked = self.db.load_linked_track_ids().unwrap_or_default();
            let targets: Vec<rb_core::Track> = self
                .catalog
                .tracks
                .iter()
                .filter(|t| {
                    t.in_library
                        && t.id.0 > 0
                        && t.subsong_index.is_none()
                        && !t.is_stream()
                        && !linked.contains(&t.id)
                })
                .map(|t| (**t).clone())
                .collect();
            if targets.is_empty() {
                self.log("All library tracks are already entity-linked.");
            } else {
                self.active_bg_jobs += 1;
                self.log(format!(
                    "Identifying {} unlinked library track(s) via Chromaprint / AcoustID...",
                    targets.len()
                ));
                jobs::spawn_acoustid_identify(
                    self.db_path.clone(),
                    self.acoustid.clone(),
                    targets,
                    self.bg_tx.clone(),
                );
            }
        }
    }

    pub(crate) fn schedule_frame_repaint(
        &self,
        ctx: &egui::Context,
        is_playing: bool,
        has_spec: bool,
        has_vu: bool,
        reactive_active: bool,
    ) {
        if self.window_hidden {
            return;
        }
        let high_fps_active = has_spec
            || has_vu
            || reactive_active
            || self.seeking_ms.is_some()
            || self.visualizers.spectrum_visual.bass_energy > 0.002;
        if (is_playing && high_fps_active)
            || (!is_playing && self.visualizers.spectrum_visual.bass_energy > 0.002)
        {
            ctx.request_repaint();
        } else if is_playing {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.scanning || self.active_bg_jobs > 0 || self.lastfm_status.auth_in_progress {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

