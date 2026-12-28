use eframe::egui;
use image::imageops::FilterType;
use std::sync::OnceLock;

const SONDE_MARK_PNG: &[u8] = include_bytes!("../assets/sonde_mark.png");

fn base_sonde_mark_image() -> &'static image::RgbaImage {
    static MARK: OnceLock<image::RgbaImage> = OnceLock::new();
    MARK.get_or_init(|| {
        image::load_from_memory_with_format(SONDE_MARK_PNG, image::ImageFormat::Png)
            .expect("embedded assets/sonde_mark.png must decode cleanly")
            .into_rgba8()
    })
}

/// Renders the transparent geometric Sonde PNG mark resized cleanly via Lanczos3 to `size x size` RGBA bytes.
pub fn build_sonde_icon_rgba(_accent_rgb: [u8; 3], size: u32) -> Vec<u8> {
    let size = size.max(16);
    let base = base_sonde_mark_image();
    if base.width() == size && base.height() == size {
        return base.as_raw().clone();
    }
    image::imageops::resize(base, size, size, FilterType::Lanczos3).into_raw()
}

/// Builds an `egui::IconData` from the transparent geometric Sonde PNG mark for the window/taskbar icon.
pub fn build_sonde_icon_data(accent_rgb: [u8; 3], size: u32) -> egui::IconData {
    let size = size.max(16);
    egui::IconData {
        rgba: build_sonde_icon_rgba(accent_rgb, size),
        width: size,
        height: size,
    }
}

/// Returns a cached GPU texture handle for the transparent geometric Sonde mark (no card backdrop).
pub(crate) fn sonde_mark_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let key = egui::Id::unique("sonde_brand_mark_tex_v1");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return tex;
    }
    let base = base_sonde_mark_image();
    let img = egui::ColorImage::from_rgba_unmultiplied(
        [base.width() as usize, base.height() as usize],
        base.as_raw(),
    );
    let tex = ctx.load_texture("sonde_brand_mark", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonde_icon_rgba_decodes_png_with_transparent_corners_and_opaque_core() {
        let icon = build_sonde_icon_data([58, 102, 152], 32);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        assert_eq!(icon.rgba.len(), 32 * 32 * 4);
        // Outer corner outside the geometric mark is transparent
        assert_eq!(icon.rgba[3], 0);
        // Center focal dot is opaque and bright off-white
        let mid = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(icon.rgba[mid + 3], 255);
        assert!(icon.rgba[mid] > 200 && icon.rgba[mid + 1] > 200 && icon.rgba[mid + 2] > 200);
    }
}
