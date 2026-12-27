use crate::i18n::{t, tf};
use crate::icons::{IconKind, contrast_ink, paint_icon};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{Align, ColorImage, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};

/// Lazily decodes and caches a release cover thumbnail texture for preview display.
#[derive(Default)]
pub(crate) struct CoverPreviewCache {
    texture: Option<egui::TextureHandle>,
    attempted: bool,
}

impl CoverPreviewCache {
    pub(crate) fn reset(&mut self) {
        self.texture = None;
        self.attempted = false;
    }

    pub(crate) fn ensure_loaded(
        &mut self,
        ctx: &egui::Context,
        tex_id: &str,
        bytes: Option<&[u8]>,
    ) -> Option<&egui::TextureHandle> {
        if self.texture.is_none()
            && !self.attempted
            && let Some(raw) = bytes
        {
            self.attempted = true;
            if let Ok(decoded) = image::load_from_memory(raw) {
                let thumb = decoded.thumbnail(128, 128);
                let rgba = thumb.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                self.texture = Some(ctx.load_texture(
                    tex_id,
                    color_img,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.texture.as_ref()
    }
}

pub(crate) struct LookupCandidate<'a> {
    pub selected: bool,
    pub title_line: String,
    pub year_badge: Option<&'a str>,
    pub meta_line: String,
}

pub(crate) struct LookupDetailHeader<'a> {
    pub title: String,
    pub meta_lines: Vec<String>,
    pub cover_tex: Option<&'a egui::TextureHandle>,
}

pub(crate) struct LookupTrackRow<'a> {
    pub pos: &'a str,
    pub remote_title: &'a str,
    pub duration_ms: Option<u64>,
    pub local_title: Option<&'a str>,
}

pub(crate) struct LookupSplitResult {
    pub clicked_candidate: Option<usize>,
    pub apply_clicked: bool,
    pub close_clicked: bool,
}

pub(crate) fn accent_button(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    enabled: bool,
    label: &str,
    min_size: Vec2,
) -> egui::Response {
    let text = RichText::new(label).strong();
    let btn = if enabled {
        egui::Button::new(text.color(contrast_ink(tokens.accent)))
            .fill(tokens.accent)
            .stroke(Stroke::NONE)
            .min_size(min_size)
    } else {
        egui::Button::new(text).min_size(min_size)
    };
    ui.add_enabled(enabled, btn)
}

/// Renders the proportional search bar with focus-scoped Enter submission.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_search_bar(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    artist_label: &str,
    artist_query: &mut String,
    query_label: &str,
    release_query: &mut String,
    can_search: bool,
    busy: bool,
) -> bool {
    let mut trigger_search = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (artist_w, query_w) = if ui.is_sizing_pass() {
            (120.0, 140.0)
        } else {
            let avail = ui.available_width();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let l1 = ui
                .painter()
                .layout_no_wrap(artist_label.to_owned(), font.clone(), tokens.text_primary)
                .size()
                .x;
            let l2 = ui
                .painter()
                .layout_no_wrap(query_label.to_owned(), font, tokens.text_primary)
                .size()
                .x;
            let reserved = l1 + l2 + 76.0 + 36.0 + if busy { 26.0 } else { 0.0 };
            let field_budget = (avail - reserved).max(160.0);
            let aw = (field_budget * 0.42).clamp(100.0, 260.0);
            let qw = (field_budget - aw).max(100.0);
            (aw, qw)
        };

        ui.label(artist_label);
        let artist_resp = ui.add_sized(
            [artist_w, 24.0],
            egui::TextEdit::singleline(artist_query).align(egui::Align2::LEFT_CENTER),
        );

        ui.label(query_label);
        let query_resp = ui.add_sized(
            [query_w, 24.0],
            egui::TextEdit::singleline(release_query).align(egui::Align2::LEFT_CENTER),
        );

        if accent_button(ui, tokens, can_search, t("common.search"), Vec2::new(76.0, 24.0))
            .clicked()
            || (can_search
                && (artist_resp.has_focus() || query_resp.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            trigger_search = true;
        }
        if busy {
            ui.spinner();
        }
    });
    trigger_search
}

pub(crate) fn draw_error_banner(ui: &mut egui::Ui, tokens: &ThemeTokens, err: &str) {
    let fill = tokens.danger.gamma_multiply(if tokens.is_dark { 0.14 } else { 0.10 });
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, tokens.danger.gamma_multiply(0.5)))
        .corner_radius(5.0)
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            if !ui.is_sizing_pass() {
                ui.set_width(ui.available_width());
            }
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                paint_icon(ui.painter(), icon_rect, IconKind::Warning, tokens.danger);
                ui.colored_label(tokens.danger, RichText::new(err).small());
            });
        });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_lookup_split_panes<'a>(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    candidates_title: &str,
    candidates: &[LookupCandidate<'a>],
    candidates_scroll_id: &str,
    preview_title: &str,
    detail: Option<(LookupDetailHeader<'a>, &[LookupTrackRow<'a>])>,
    detail_scroll_id: &str,
    select_prompt: &str,
    local_track_count: usize,
    can_apply: bool,
    apply_label: &str,
    busy: bool,
) -> LookupSplitResult {
    let mut res = LookupSplitResult {
        clicked_candidate: None,
        apply_clicked: false,
        close_clicked: false,
    };

    let avail_rect = ui.available_rect_before_wrap();
    // On sizing passes report a compact minimum so egui Window stays at default_size and
    // remains shrinkable; on normal frames reserve avail_rect.size() to fill the window.
    let target_space = if ui.is_sizing_pass() {
        Vec2::new(520.0, 280.0).min(avail_rect.size())
    } else {
        avail_rect.size()
    };
    ui.allocate_space(target_space);

    let full_rect = Rect::from_min_size(avail_rect.min, target_space);
    let footer_h = 30.0_f32;
    let sep_gap = 10.0_f32;
    let body_bottom = (full_rect.bottom() - footer_h - sep_gap).max(full_rect.top() + 140.0);
    let col_gap = 10.0_f32;
    let left_w = ((full_rect.width() - col_gap) * 0.42).clamp(220.0, 360.0);

    let left_rect = Rect::from_min_max(
        full_rect.min,
        Pos2::new((full_rect.left() + left_w).min(full_rect.right()), body_bottom),
    );
    let right_rect = Rect::from_min_max(
        Pos2::new((left_rect.right() + col_gap).min(full_rect.right()), full_rect.top()),
        Pos2::new(full_rect.right(), body_bottom),
    );
    let footer_rect = Rect::from_min_max(
        Pos2::new(full_rect.left(), (body_bottom + sep_gap).min(full_rect.bottom())),
        full_rect.max,
    );

    // Left panel: release candidates
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    left_ui.set_clip_rect(left_ui.clip_rect().intersect(left_rect));
    panel_frame(tokens).show(&mut left_ui, |ui| {
        ui.set_min_size(Vec2::new(
            (left_rect.width() - 18.0).max(80.0),
            (left_rect.height() - 18.0).max(80.0),
        ));
        ui.horizontal(|ui| {
            ui.label(RichText::new(candidates_title).strong().size(12.5));
            if !candidates.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{}", candidates.len()))
                            .small()
                            .color(tokens.text_muted),
                    );
                });
            }
        });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        egui::ScrollArea::vertical()
            .id_salt(candidates_scroll_id)
            .max_height(ui.available_height().max(40.0))
            .auto_shrink([false, false])
            .show_kassette(ui, |ui| {
                if candidates.is_empty() {
                    if !busy {
                        ui.add_space(16.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(t("modals.musicbrainz.empty_results_hint"))
                                    .small()
                                    .color(tokens.text_muted),
                            );
                        });
                    }
                    return;
                }
                ui.spacing_mut().item_spacing.y = 4.0;
                for (idx, c) in candidates.iter().enumerate() {
                    if draw_candidate_card(ui, tokens, c).clicked() {
                        res.clicked_candidate = Some(idx);
                    }
                }
            });
    });

    // Right panel: metadata + cover + track comparison
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    right_ui.set_clip_rect(right_ui.clip_rect().intersect(right_rect));
    panel_frame(tokens).show(&mut right_ui, |ui| {
        ui.set_min_size(Vec2::new(
            (right_rect.width() - 18.0).max(80.0),
            (right_rect.height() - 18.0).max(80.0),
        ));
        ui.label(RichText::new(preview_title).strong().size(12.5));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);

        if let Some((header, rows)) = detail {
            draw_detail_header_card(ui, tokens, &header, rows.len(), local_track_count);
            ui.add_space(6.0);
            draw_track_comparison_table(ui, tokens, detail_scroll_id, rows);
        } else {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(select_prompt).small().color(tokens.text_muted));
            });
        }
    });

    // Bottom footer bar
    ui.painter().hline(
        full_rect.left()..=full_rect.right(),
        (body_bottom + 4.0).round(),
        Stroke::new(1.0, tokens.border_subtle),
    );
    let mut footer_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(footer_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    footer_ui.set_clip_rect(footer_ui.clip_rect().intersect(footer_rect));

    let count_s = local_track_count.to_string();
    footer_ui.label(
        RichText::new(tf("modals.musicbrainz.local_tracks", &[("count", &count_s)]))
            .small()
            .color(tokens.text_muted),
    );

    footer_ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if accent_button(ui, tokens, can_apply, apply_label, Vec2::new(118.0, 26.0)).clicked() {
            res.apply_clicked = true;
        }
        if ui
            .add(egui::Button::new(t("common.close")).min_size(Vec2::new(76.0, 26.0)))
            .clicked()
        {
            res.close_clicked = true;
        }
    });

    res
}

fn panel_frame(tokens: &ThemeTokens) -> egui::Frame {
    egui::Frame::NONE
        .fill(tokens.bg_canvas)
        .stroke(Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(6.0)
        .inner_margin(Margin::same(8))
}

fn draw_candidate_card(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    c: &LookupCandidate<'_>,
) -> egui::Response {
    let w = ui.available_width();
    let card_h = if c.meta_line.is_empty() { 30.0 } else { 44.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, card_h), Sense::click());

    let fill = if c.selected {
        tokens.accent_soft
    } else if resp.hovered() {
        tokens.bg_elevated
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if c.selected {
        Stroke::new(1.0, tokens.accent.gamma_multiply(0.55))
    } else {
        Stroke::NONE
    };
    ui.painter().rect(rect, CornerRadius::same(5), fill, stroke, egui::StrokeKind::Inside);

    if c.selected {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 2.0, rect.top() + 6.0),
            Pos2::new(rect.left() + 5.0, rect.bottom() - 6.0),
        );
        ui.painter().rect_filled(bar, 1.5, tokens.accent);
    }

    let inner = rect.shrink2(Vec2::new(10.0, 5.0));
    let mut card_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    card_ui.set_clip_rect(card_ui.clip_rect().intersect(inner));
    card_ui.spacing_mut().item_spacing.y = 2.0;

    card_ui.horizontal(|ui| {
        if let Some(year) = c.year_badge.filter(|y| !y.is_empty()) {
            let badge_w = 40.0;
            let title_w = (ui.available_width() - badge_w - 6.0).max(40.0);
            ui.add_sized(
                [title_w, 16.0],
                egui::Label::new(
                    RichText::new(&c.title_line)
                        .strong()
                        .size(12.0)
                        .color(tokens.text_primary),
                )
                .truncate()
                .selectable(false),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                egui::Frame::NONE
                    .fill(tokens.bg_surface)
                    .stroke(Stroke::new(1.0, tokens.border_subtle))
                    .corner_radius(3.0)
                    .inner_margin(Margin::symmetric(5, 1))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(year).small().color(tokens.text_muted),
                            )
                            .selectable(false),
                        );
                    });
            });
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(&c.title_line)
                        .strong()
                        .size(12.0)
                        .color(tokens.text_primary),
                )
                .truncate()
                .selectable(false),
            );
        }
    });

    if !c.meta_line.is_empty() {
        card_ui.add(
            egui::Label::new(
                RichText::new(&c.meta_line)
                    .small()
                    .color(tokens.text_muted),
            )
            .truncate()
            .selectable(false),
        );
    }

    resp
}

fn draw_detail_header_card(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    header: &LookupDetailHeader<'_>,
    remote_track_count: usize,
    local_track_count: usize,
) {
    egui::Frame::NONE
        .fill(tokens.bg_surface)
        .stroke(Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(5.0)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            if !ui.is_sizing_pass() {
                ui.set_width(ui.available_width());
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let thumb_size = Vec2::splat(60.0);
                let (thumb_rect, _) = ui.allocate_exact_size(thumb_size, Sense::hover());
                if let Some(tex) = header.cover_tex {
                    egui::Image::new(tex)
                        .fit_to_exact_size(thumb_size)
                        .corner_radius(4.0)
                        .paint_at(ui, thumb_rect);
                    ui.painter().rect_stroke(
                        thumb_rect,
                        CornerRadius::same(4),
                        Stroke::new(1.0, tokens.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    ui.painter().rect(
                        thumb_rect,
                        CornerRadius::same(4),
                        tokens.bg_elevated,
                        Stroke::new(1.0, tokens.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    paint_icon(
                        ui.painter(),
                        thumb_rect.shrink(18.0),
                        IconKind::Disc,
                        tokens.text_muted,
                    );
                }

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(&header.title)
                                .strong()
                                .size(13.0)
                                .color(tokens.text_primary),
                        )
                        .truncate(),
                    );
                    for line in &header.meta_lines {
                        if !line.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line).small().color(tokens.text_muted),
                                )
                                .truncate(),
                            );
                        }
                    }
                    if remote_track_count != local_track_count {
                        let r_s = remote_track_count.to_string();
                        let l_s = local_track_count.to_string();
                        ui.horizontal(|ui| {
                            let (warn_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            paint_icon(ui.painter(), warn_rect, IconKind::Warning, tokens.warn);
                            ui.label(
                                RichText::new(tf(
                                    "modals.musicbrainz.track_count_mismatch",
                                    &[("remote", &r_s), ("local", &l_s)],
                                ))
                                .small()
                                .color(tokens.warn),
                            );
                        });
                    }
                });
            });
        });
}

fn draw_track_comparison_table<'a>(
    ui: &mut egui::Ui,
    tokens: &ThemeTokens,
    scroll_id: &str,
    rows: &[LookupTrackRow<'a>],
) {
    let pos_w = 34.0;
    let arrow_w = 20.0;

    egui::Frame::NONE
        .fill(tokens.bg_canvas)
        .stroke(Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(5.0)
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            // Sticky opaque table header pinned above the scroll area
            let hdr_frame = egui::Frame::NONE
                .fill(tokens.bg_elevated)
                .corner_radius(CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin::symmetric(6, 5))
                .show(ui, |ui| {
                    let hdr_w = ui.available_width();
                    let col_w = ((hdr_w - pos_w - arrow_w - 16.0) * 0.5).max(70.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add_sized(
                            [pos_w, 16.0],
                            egui::Label::new(
                                RichText::new(t("modals.musicbrainz.col_pos"))
                                    .small()
                                    .strong()
                                    .color(tokens.text_muted),
                            ),
                        );
                        ui.add_sized(
                            [col_w, 16.0],
                            egui::Label::new(
                                RichText::new(t("modals.musicbrainz.col_release_track"))
                                    .small()
                                    .strong()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                        ui.add_space(arrow_w);
                        ui.add_sized(
                            [col_w, 16.0],
                            egui::Label::new(
                                RichText::new(t("modals.musicbrainz.col_local_track"))
                                    .small()
                                    .strong()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    });
                });

            let hdr_rect = hdr_frame.response.rect;
            ui.painter().hline(
                hdr_rect.left()..=hdr_rect.right(),
                hdr_rect.bottom(),
                Stroke::new(1.0, tokens.border_subtle),
            );

            let body_max_h = (ui.available_height() - 2.0).max(40.0);
            egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .max_height(body_max_h)
                .auto_shrink([false, false])
                .show_kassette(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let row_w = ui.available_width();
                    for (idx, row) in rows.iter().enumerate() {
                        let (row_rect, _) =
                            ui.allocate_exact_size(Vec2::new(row_w, 22.0), Sense::hover());
                        if idx % 2 == 1 {
                            ui.painter().rect_filled(row_rect, 2.0, tokens.row_alt);
                        }

                        let inner = row_rect.shrink2(Vec2::new(6.0, 2.0));
                        let mut row_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner)
                                .layout(egui::Layout::left_to_right(Align::Center)),
                        );
                        row_ui.set_clip_rect(row_ui.clip_rect().intersect(inner));
                        row_ui.spacing_mut().item_spacing.x = 4.0;

                        let cell_col_w =
                            ((inner.width() - pos_w - arrow_w - 12.0) * 0.5).max(60.0);

                        row_ui.add_sized(
                            [pos_w, 18.0],
                            egui::Label::new(
                                RichText::new(row.pos).small().color(tokens.text_muted),
                            )
                            .truncate(),
                        );

                        let dur = row
                            .duration_ms
                            .map(|ms| format!(" ({})", rb_core::format_duration_ms(ms)))
                            .unwrap_or_default();
                        let remote_text = format!("{}{dur}", row.remote_title);
                        row_ui.add_sized(
                            [cell_col_w, 18.0],
                            egui::Label::new(
                                RichText::new(remote_text)
                                    .small()
                                    .color(tokens.text_primary),
                            )
                            .truncate(),
                        );

                        row_ui.add_sized(
                            [arrow_w, 18.0],
                            egui::Label::new(
                                RichText::new("->").small().color(tokens.text_muted),
                            ),
                        );

                        let (local_text, local_color) = match row.local_title {
                            Some(t) => (t, tokens.text_primary),
                            None => ("-", tokens.warn),
                        };
                        row_ui.add_sized(
                            [cell_col_w, 18.0],
                            egui::Label::new(
                                RichText::new(local_text).small().color(local_color),
                            )
                            .truncate(),
                        );
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modals::discogs::{DiscogsDialog, show_discogs_dialog};
    use crate::theme::{ThemeConfig, ThemeTokens};
    use rb_services::discogs::{DiscogsReleaseDetail, DiscogsReleaseSummary, DiscogsTrackInfo};

    #[test]
    fn discogs_dialog_renders_without_collapsing_with_single_result() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut dlg = DiscogsDialog::default();
        dlg.open = true;
        dlg.artist_query = "Otyken".into();
        dlg.release_query = "Belief".into();
        dlg.candidates = vec![DiscogsReleaseSummary {
            id: 1,
            title: "Belief".into(),
            artist: "Otyken".into(),
            year: "2023".into(),
            country: "RU".into(),
            label: "Aboriginal".into(),
            catno: "none".into(),
            format: "File, AIFF, Single".into(),
        }];
        dlg.selected_id = Some(1);
        dlg.detail = Some((
            DiscogsReleaseDetail {
                id: 1,
                title: "Belief".into(),
                artist: "Otyken".into(),
                year: "2023-12-15".into(),
                country: "RU".into(),
                label: "Aboriginal".into(),
                catno: "none".into(),
                format: "Single".into(),
                genres: vec!["Electronic".into()],
                styles: vec!["Drum n Bass".into()],
                tracks: vec![DiscogsTrackInfo {
                    position: "1".into(),
                    title: "Belief".into(),
                    duration_ms: Some(230_000),
                }],
                cover_url: None,
            },
            None,
        ));

        let mut last_size = Vec2::ZERO;
        for _ in 0..4 {
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                ..Default::default()
            });
            let act = show_discogs_dialog(&ctx, &mut dlg, true, &tokens);
            assert!(act.is_none());
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            if let Some(r) = ctx.memory(|m| m.area_rect(egui::Id::unique("kassette_discogs_lookup")))
            {
                last_size = r.size();
            }
        }
        assert!(
            (last_size.x - 820.0).abs() <= 6.0 && (last_size.y - 560.0).abs() <= 6.0,
            "expected modal to stay near default 820x560 without expanding or collapsing, got {last_size:?}"
        );
    }

    #[test]
    fn discogs_dialog_scrolls_many_tracks_without_expanding_window() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut dlg = DiscogsDialog::default();
        dlg.open = true;
        dlg.candidates = vec![DiscogsReleaseSummary {
            id: 2,
            title: "Long Album".into(),
            artist: "Artist".into(),
            year: "2025".into(),
            country: "US".into(),
            label: "Label".into(),
            catno: "CAT01".into(),
            format: "CD".into(),
        }];
        dlg.selected_id = Some(2);
        let tracks: Vec<DiscogsTrackInfo> = (1..=20)
            .map(|i| DiscogsTrackInfo {
                position: format!("{i}"),
                title: format!("Track {i}"),
                duration_ms: Some(180_000),
            })
            .collect();
        dlg.detail = Some((
            DiscogsReleaseDetail {
                id: 2,
                title: "Long Album".into(),
                artist: "Artist".into(),
                year: "2025".into(),
                country: "US".into(),
                label: "Label".into(),
                catno: "CAT01".into(),
                format: "CD".into(),
                genres: vec![],
                styles: vec![],
                tracks,
                cover_url: None,
            },
            None,
        ));

        let mut last_size = Vec2::ZERO;
        for _ in 0..4 {
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                ..Default::default()
            });
            let _ = show_discogs_dialog(&ctx, &mut dlg, true, &tokens);
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            if let Some(r) = ctx.memory(|m| m.area_rect(egui::Id::unique("kassette_discogs_lookup")))
            {
                last_size = r.size();
            }
        }
        assert!(
            (last_size.x - 820.0).abs() <= 6.0 && (last_size.y - 560.0).abs() <= 6.0,
            "expected 20-track modal to stay near 820x560, got {last_size:?}"
        );
    }
}

