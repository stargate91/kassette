use egui::{FontData, FontDefinitions, FontFamily, FontId, TextStyle};

/// Custom `egui::FontFamily` name registered for IBM Plex Sans SemiBold headings and emphasis.
pub const FONT_FAMILY_SEMIBOLD: &str = "SemiBold";

const IBM_PLEX_SANS_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
const IBM_PLEX_SANS_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf");
const IBM_PLEX_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");

/// Installs bundled SIL OFL IBM Plex Sans and IBM Plex Mono fonts without touching OS font folders.
///
/// Retains `egui::FontDefinitions::default()` entries after the embedded faces so CJK, emoji,
/// and uncommon symbols continue to render via egui's built-in fallback fonts.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "ibm_plex_sans".to_owned(),
        FontData::from_static(IBM_PLEX_SANS_REGULAR).into(),
    );
    fonts.font_data.insert(
        "ibm_plex_sans_semibold".to_owned(),
        FontData::from_static(IBM_PLEX_SANS_SEMIBOLD).into(),
    );
    fonts.font_data.insert(
        "ibm_plex_mono".to_owned(),
        FontData::from_static(IBM_PLEX_MONO_REGULAR).into(),
    );

    let prop_fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "ibm_plex_sans".to_owned());
    }

    let mut semibold_list = vec![
        "ibm_plex_sans_semibold".to_owned(),
        "ibm_plex_sans".to_owned(),
    ];
    semibold_list.extend(prop_fallbacks);
    fonts
        .families
        .insert(FontFamily::Name(FONT_FAMILY_SEMIBOLD.into()), semibold_list);

    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(0, "ibm_plex_mono".to_owned());
    }

    ctx.set_fonts(fonts);
}

/// Applies unified desktop typography scales across all standard egui text styles.
pub fn configure_text_styles(style: &mut egui::Style) {
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(17.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.5));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.0));
}

/// Returns a `FontId` bound to the bundled IBM Plex Sans SemiBold face.
pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_FAMILY_SEMIBOLD.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_install_without_os_dependencies() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("Árvíztűrő tükörfúrógép / 日本語");
            ui.label(egui::RichText::new("SemiBold").font(semibold_font(13.0)));
            ui.monospace("00:03:45.120");
        });
        out.textures_delta.clear();
    }
}
