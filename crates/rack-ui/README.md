# rack-ui

Shared theme engine, embedded typography, frameless window chrome, and desktop widgets for `egui` (`0.38`).

Built as the common UI chassis for Rust desktop applications (Kassette, Krate, Gazelle Herder), `rack-ui` eliminates boilerplate around semantic color tokens, Light/Dark system theme switching, overlay scrollbars, undecorated OS window management, and custom-chromed floating modals.

---

## Modules

```text
src/tokens.rs         ThemePreset (7 palettes), ThemeSpec, ThemeTokens, color math & contrast helpers
src/apply.rs          apply_theme, apply_theme_preference (Dark/Light/System), UI zoom & token cache
src/fonts.rs          Embedded IBM Plex Sans (Regular/SemiBold) + IBM Plex Mono (SIL OFL) setup
src/scrollbar.rs      RackScrollbarPalette, scoped ScrollArea extensions (show_rack, show_rows_rack)
src/window_chrome.rs  Frameless titlebar, vector min/max/close controls, 8-way resize edges, bounds clamp
src/themed_window.rs  Custom-chromed floating/modal windows with maximize toggle & layered Esc handling
src/widgets.rs        section_card, section_header, search_filter_input, clear_icon_button, pane_pill_button
```

---

## Features

- **7 Built-in Theme Presets**: `GraphiteBlack` (default studio chassis), `PaperLight`, `KassetteMidnight`, `NordicSlate`, `WarmAnalog`, `CatppuccinMocha`, and `ClassicFoobar`.
- **Semantic Token Engine**: `ThemeTokens` resolves 18 semantic colors (`bg_canvas`, `bg_surface`, `bg_elevated`, `bg_header`, `bg_input`, `bg_hover`, `bg_active`, `row_alt`, `border_subtle`, `text_primary`, `text_muted`, `accent`, `accent_text`, `accent_soft`, `success`, `warn`, `danger`) from a compact `ThemeSpec` (`preset`, `accent_rgb`, `ui_scale`).
- **Accessible Accent Contrast**: `accent_text` automatically lifts dark accent fills on dark surfaces and deepens bright accents on light surfaces, while `contrast_ink` selects crisp foreground ink over arbitrary RGB badges.
- **System Theme & Zoom Support**: `apply_theme_preference` registers both Dark and Light `egui::Visuals` variants so `egui::ThemePreference::System` switches seamlessly without losing custom tokens, and clamps `ui_scale` cleanly to `0.75..=2.0`.
- **Zero-OS-Dependency Typography**: Bundles `IBM Plex Sans` (Regular + SemiBold) and `IBM Plex Mono` directly into the binary while keeping `egui`'s default fallback font chain intact for CJK and special glyphs. Exposes `FONT_FAMILY_SEMIBOLD` and `semibold_font(size)`.
- **Scoped Overlay Scrollbars**: `RackScrollAreaExt` (`show_rack`, `show_rows_rack`) styles floating scrollbar tracks and accent handles via `begin_rack_scrollbar` / `restore_rack_scrollbar` without leaking `Visuals` changes into inner scrolled widgets.
- **Frameless Window Chrome**:
  - `show_title_bar` and `draw_titlebar_drag_strip` with cached title galley and double-click maximize
  - Vector `draw_window_controls` (Minimize, Maximize/Restore, Close) with localizable `WindowControlLabels`
  - `handle_window_resize_edges` for a 1px perimeter border and 8-direction OS edge resizing
  - `compute_restored_window_rect` to keep restored windows clamped within monitor bounds
- **Themed Floating & Modal Windows**: `show_themed_window`, `show_themed_window_maximizable`, and `show_themed_window_with_labels` render custom accent-pill titlebars, optional full-viewport maximize toggles, popup-aware `Escape` dismissal, and layered z-order tracking (`mark_window_open_state`) so `Escape` closes only the top-most window.
- **Ready-to-Use Desktop Widgets**: `section_card`, `section_header`, `pane_pill_button`, `clear_icon_button`, and `search_filter_input` (vector magnifying glass, focus border, `Enter` submit, `Escape` or button clear).

---

## Quick Start

Add `rack-ui` to your `Cargo.toml`:

```toml
[dependencies]
rack-ui = { path = "../rack-ui" }
```

Install bundled fonts once at startup, apply a theme on frame setup/changes, and draw frameless chrome + widgets:

```rust
use rack_ui::{
    ThemePreset, ThemeSpec, WindowControlLabels, apply_theme, handle_window_resize_edges,
    install_fonts, section_card, show_themed_window, show_title_bar,
};

// Startup (once):
install_fonts(&ctx);
let spec = ThemeSpec::new(ThemePreset::GraphiteBlack, [58, 102, 152]).with_scale(1.0);
let tokens = apply_theme(&ctx, &spec);

// Per-frame undecorated window chrome:
handle_window_resize_edges(&ctx, tokens.border_subtle);
egui::Panel::top("titlebar").show(&ctx, |ui| {
    show_title_bar(
        ui,
        &tokens,
        "My App",
        &WindowControlLabels::default(),
        |ui| { ui.label("Menu"); },
        |_ui| {},
    );
});

// Content & themed modal:
egui::CentralPanel::default().show(&ctx, |ui| {
    section_card(ui, "General", &tokens, |ui| {
        ui.label("Ready.");
    });
});
```

---

## License

Dual-licensed under either of:

- MIT License
- Apache License, Version 2.0

at your option. Embedded fonts (`assets/fonts/`) are licensed under the SIL Open Font License 1.1 (`assets/fonts/OFL.txt`).

