use crate::fonts::configure_text_styles;
use crate::scrollbar::rack_scroll_style;
use crate::tokens::{ThemeSpec, ThemeTokens};
use egui::{CornerRadius, Stroke};

fn tokens_cache_id(theme: egui::Theme) -> egui::Id {
    egui::Id::unique("rack_ui_cached_theme_tokens").with(theme)
}

/// Applies the unified `rack-ui` theme, typography, spacing, and scrollbar style to `ctx`.
pub fn apply_theme(ctx: &egui::Context, spec: &ThemeSpec) -> ThemeTokens {
    let tokens = ThemeTokens::from_spec(spec);
    apply_tokens_internal(ctx, tokens, spec.ui_scale)
}

/// Applies pre-resolved [`ThemeTokens`] (e.g. from an external Noctalia palette) to `ctx`.
pub fn apply_theme_tokens(ctx: &egui::Context, tokens: ThemeTokens, ui_scale: f32) -> ThemeTokens {
    apply_tokens_internal(ctx, tokens, ui_scale)
}

fn apply_tokens_internal(ctx: &egui::Context, tokens: ThemeTokens, ui_scale: f32) -> ThemeTokens {
    configure_visuals_for_tokens(ctx, tokens);
    let egui_theme = if tokens.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    apply_zoom(ctx, ui_scale);
    tokens
}

/// Configures both Dark and Light `rack-ui` variants and selects an [`egui::ThemePreference`].
///
/// Useful for apps supporting `ThemeMode::System` alongside explicit Dark/Light toggles.
pub fn apply_theme_preference(
    ctx: &egui::Context,
    dark_spec: &ThemeSpec,
    light_spec: &ThemeSpec,
    preference: egui::ThemePreference,
) -> ThemeTokens {
    let dark_tokens = configure_visuals_for_tokens(ctx, ThemeTokens::from_spec(dark_spec));
    let light_tokens = configure_visuals_for_tokens(ctx, ThemeTokens::from_spec(light_spec));
    ctx.set_theme(preference);
    let active = ctx.theme();
    let active_scale = match active {
        egui::Theme::Dark => dark_spec.ui_scale,
        egui::Theme::Light => light_spec.ui_scale,
    };
    apply_zoom(ctx, active_scale);
    match active {
        egui::Theme::Dark => dark_tokens,
        egui::Theme::Light => light_tokens,
    }
}

fn apply_zoom(ctx: &egui::Context, ui_scale: f32) {
    let zoom = ui_scale.clamp(0.75, 2.0);
    if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
        ctx.set_zoom_factor(zoom);
    }
}

fn configure_visuals_for_tokens(ctx: &egui::Context, tokens: ThemeTokens) -> ThemeTokens {

    let mut visuals = if tokens.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = tokens.bg_surface;
    visuals.window_fill = tokens.bg_elevated;
    visuals.extreme_bg_color = tokens.bg_canvas;
    visuals.faint_bg_color = tokens.row_alt;
    visuals.override_text_color = Some(tokens.text_primary);
    visuals.window_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(6);

    visuals.widgets.noninteractive.bg_fill = tokens.bg_surface;
    visuals.widgets.noninteractive.weak_bg_fill = tokens.bg_canvas;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tokens.text_muted);

    visuals.widgets.inactive.bg_fill = tokens.bg_input;
    visuals.widgets.inactive.weak_bg_fill = tokens.bg_input;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, tokens.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = tokens.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = tokens.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.accent.gamma_multiply(0.75));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = tokens.bg_active;
    visuals.widgets.active.weak_bg_fill = tokens.bg_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, tokens.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, tokens.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.widgets.open.bg_fill = tokens.bg_active;
    visuals.widgets.open.weak_bg_fill = tokens.bg_active;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, tokens.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, tokens.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(4);

    visuals.selection.bg_fill = tokens
        .accent
        .gamma_multiply(if tokens.is_dark { 0.34 } else { 0.25 });
    visuals.selection.stroke = Stroke::new(1.0, tokens.accent);
    visuals.hyperlink_color = tokens.accent_text;

    let egui_theme = if tokens.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };

    ctx.set_visuals_of(egui_theme, visuals);
    ctx.style_mut_of(egui_theme, |style| {
        configure_text_styles(style);
        style.spacing.item_spacing = egui::vec2(6.0, 5.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.window_margin = egui::Margin::same(10);
        style.spacing.scroll = rack_scroll_style();
    });

    ctx.data_mut(|d| d.insert_temp(tokens_cache_id(egui_theme), tokens));
    tokens
}

/// Returns the most recently applied [`ThemeTokens`] for the active theme, or defaults if unset.
/// Reads cached theme tokens installed by [`apply_theme`] or [`apply_theme_preference`].
pub fn theme_tokens(ctx: &egui::Context) -> ThemeTokens {
    let active = ctx.theme();
    ctx.data(|d| d.get_temp::<ThemeTokens>(tokens_cache_id(active)))
        .unwrap_or_else(|| {
            panic!(
                "rack_ui::theme_tokens called for {:?} before apply_theme/apply_theme_preference initialized tokens",
                active
            )
        })
}
