use egui::{FontData, FontDefinitions, FontFamily, FontId, TextStyle};

/// Custom `egui::FontFamily` name registered for IBM Plex Sans SemiBold headings and emphasis.
pub const FONT_FAMILY_SEMIBOLD: &str = "SemiBold";

const IBM_PLEX_SANS_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
const IBM_PLEX_SANS_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf");
const IBM_PLEX_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");

/// Installs bundled SIL OFL IBM Plex Sans and IBM Plex Mono fonts, plus optional OS-installed
/// CJK fallback fonts (so Japanese, Chinese, and Korean UI strings and song metadata render cleanly
/// without bloating the binary).
///
/// Retains `egui::FontDefinitions::default()` entries after the embedded faces so emoji and
/// uncommon symbols continue to render via egui's built-in fallback fonts.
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

    let cjk_fallbacks = load_os_cjk_fallbacks(&mut fonts);

    let prop_fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "ibm_plex_sans".to_owned());
        for name in &cjk_fallbacks {
            list.push(name.clone());
        }
    }

    let mut semibold_list = vec![
        "ibm_plex_sans_semibold".to_owned(),
        "ibm_plex_sans".to_owned(),
    ];
    semibold_list.extend(prop_fallbacks);
    for name in &cjk_fallbacks {
        semibold_list.push(name.clone());
    }
    fonts
        .families
        .insert(FontFamily::Name(FONT_FAMILY_SEMIBOLD.into()), semibold_list);

    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(0, "ibm_plex_mono".to_owned());
        for name in &cjk_fallbacks {
            list.push(name.clone());
        }
    }

    ctx.set_fonts(fonts);
}

fn load_os_cjk_fallbacks(fonts: &mut FontDefinitions) -> Vec<String> {
    let groups: &[(&str, &[&str])] = if cfg!(target_os = "windows") {
        &[
            (
                "os_cjk_jp",
                &[
                    r"C:\Windows\Fonts\YuGothR.ttc",
                    r"C:\Windows\Fonts\meiryo.ttc",
                    r"C:\Windows\Fonts\msgothic.ttc",
                ],
            ),
            (
                "os_cjk_sc",
                &[
                    r"C:\Windows\Fonts\msyh.ttc",
                    r"C:\Windows\Fonts\simsun.ttc",
                ],
            ),
            ("os_cjk_kr", &[r"C:\Windows\Fonts\malgun.ttf"]),
        ]
    } else if cfg!(target_os = "macos") {
        &[
            ("os_cjk_jp", &["/System/Library/Fonts/Hiragino Sans GB.ttc"]),
            ("os_cjk_sc", &["/System/Library/Fonts/PingFang.ttc"]),
            (
                "os_cjk_kr",
                &["/System/Library/Fonts/AppleSDGothicNeo.ttc"],
            ),
        ]
    } else {
        &[
            (
                "os_cjk_jp",
                &[
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJKjp-Regular.otf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJKjp-Regular.otf",
                    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
                    "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
                ],
            ),
            (
                "os_cjk_sc",
                &[
                    "/usr/share/fonts/noto-cjk/NotoSansCJKsc-Regular.otf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
                    "/usr/share/fonts/google-noto-cjk/NotoSansCJKsc-Regular.otf",
                ],
            ),
            (
                "os_cjk_kr",
                &[
                    "/usr/share/fonts/noto-cjk/NotoSansCJKkr-Regular.otf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJKkr-Regular.otf",
                    "/usr/share/fonts/google-noto-cjk/NotoSansCJKkr-Regular.otf",
                ],
            ),
        ]
    };

    let mut loaded = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();
    for &(name, candidates) in groups {
        for &path in candidates {
            if seen_paths.contains(path) {
                continue;
            }
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert(name.to_owned(), FontData::from_owned(bytes).into());
                loaded.push(name.to_owned());
                seen_paths.insert(path);
                break;
            }
        }
    }
    loaded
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
