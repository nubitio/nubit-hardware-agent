//! The tray icon: the Nubit Labs isotype, in color or as a single-color silhouette.

use tray_icon::Icon;

/// Height of the icon in pixels. The width follows the isotype's proportions, so it
/// fills the tray's height the way its neighbours do instead of shrinking into a square.
const HEIGHT: u32 = 64;
/// Clear space around the isotype.
const PADDING: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconStyle {
    /// Whatever suits the platform: see [`build_tray_icon`].
    Auto,
    Color,
    Dark,
    Light,
}

impl TrayIconStyle {
    pub fn parse(style: &str) -> Self {
        match style.trim().to_ascii_lowercase().as_str() {
            "color" | "brand" | "blue" => Self::Color,
            "light" | "white" => Self::Light,
            "dark" | "black" | "mono" | "monochrome" => Self::Dark,
            _ => Self::Auto,
        }
    }
}

/// Whether the icon should be handed to macOS as a template image, which the system
/// tints itself. The menu bar's colour follows the wallpaper rather than the light or
/// dark setting, so only the system knows which tint is visible. Explicit styles are
/// left as the person chose.
pub fn is_template(style: &str) -> bool {
    cfg!(target_os = "macos") && TrayIconStyle::parse(style) == TrayIconStyle::Auto
}

/// Builds the tray icon. `auto` is a silhouette for macOS to tint, and the isotype in
/// its own colors elsewhere, where the tray may be light or dark and blue reads on both.
pub fn build_tray_icon(style: &str) -> Result<Icon, String> {
    let tint = match TrayIconStyle::parse(style) {
        TrayIconStyle::Auto if cfg!(target_os = "macos") => Some([0, 0, 0]),
        TrayIconStyle::Auto | TrayIconStyle::Color => None,
        TrayIconStyle::Dark => Some([20, 24, 34]),
        TrayIconStyle::Light => Some([255, 255, 255]),
    };
    let (rgba, width, height) = isotype_rgba(tint)?;
    Icon::from_rgba(rgba, width, height).map_err(|err| err.to_string())
}

/// The isotype on a transparent canvas. With `tint`, every pixel takes that
/// color and keeps only its transparency.
fn isotype_rgba(tint: Option<[u8; 3]>) -> Result<(Vec<u8>, u32, u32), String> {
    let isotype = image::load_from_memory_with_format(
        include_bytes!("../assets/brand/isotipo.png"),
        image::ImageFormat::Png,
    )
    .map_err(|err| err.to_string())?
    .to_rgba8();

    let height = HEIGHT - 2 * PADDING;
    let width =
        ((isotype.width() as f32 * height as f32 / isotype.height() as f32).round() as u32).max(1);
    let mut scaled = image::imageops::resize(
        &isotype,
        width,
        height,
        image::imageops::FilterType::Lanczos3,
    );
    if let Some([r, g, b]) = tint {
        for pixel in scaled.pixels_mut() {
            pixel.0 = [r, g, b, pixel.0[3]];
        }
    }

    let mut canvas = image::RgbaImage::new(width + 2 * PADDING, HEIGHT);
    image::imageops::overlay(&mut canvas, &scaled, i64::from(PADDING), i64::from(PADDING));
    let (canvas_width, canvas_height) = canvas.dimensions();
    Ok((canvas.into_raw(), canvas_width, canvas_height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tinted_icon_keeps_the_shape_and_takes_the_color() {
        let (color, width, height) = isotype_rgba(None).unwrap();
        let (white, ..) = isotype_rgba(Some([255, 255, 255])).unwrap();
        assert_eq!(height, HEIGHT);
        assert!(width > HEIGHT, "the isotype is wider than tall");

        let mut visible = 0;
        for (a, b) in color.chunks_exact(4).zip(white.chunks_exact(4)) {
            assert_eq!(a[3], b[3], "tinting must not change transparency");
            if b[3] > 0 {
                visible += 1;
                assert_eq!(&b[..3], &[255, 255, 255]);
            }
        }
        assert!(visible > 200, "the isotype should cover part of the icon");
    }

    #[test]
    fn unknown_styles_fall_back_to_auto() {
        assert_eq!(TrayIconStyle::parse("AUTO"), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::parse("nonsense"), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::parse(" Color "), TrayIconStyle::Color);
    }
}
