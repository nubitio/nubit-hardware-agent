//! The tray icon: a chip carrying the Nubit "N", in brand blue, dark or white.

use tray_icon::Icon;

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

/// Builds the tray icon. `auto` is the dark drawing for macOS to tint, and the blue one
/// elsewhere, where the tray may be light or dark and blue reads on both.
pub fn build_tray_icon(style: &str) -> Result<Icon, String> {
    let (rgba, width, height) = decode(png_for(TrayIconStyle::parse(style)))?;
    Icon::from_rgba(rgba, width, height).map_err(|err| err.to_string())
}

/// Windows draws tray icons at 16 to 32 px and shrinks larger ones badly, so it gets the
/// 32 px drawing; the others get 64 px for high-density screens.
macro_rules! tray_png {
    ($name:literal) => {{
        #[cfg(target_os = "windows")]
        {
            include_bytes!(concat!("../assets/tray/tray-", $name, "-32.png")).as_slice()
        }
        #[cfg(not(target_os = "windows"))]
        {
            include_bytes!(concat!("../assets/tray/tray-", $name, "-64.png")).as_slice()
        }
    }};
}

fn png_for(style: TrayIconStyle) -> &'static [u8] {
    match style {
        TrayIconStyle::Auto if cfg!(target_os = "macos") => tray_png!("dark"),
        TrayIconStyle::Auto | TrayIconStyle::Color => tray_png!("brand"),
        TrayIconStyle::Dark => tray_png!("dark"),
        TrayIconStyle::Light => tray_png!("light"),
    }
}

fn decode(png: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|err| err.to_string())?
        .to_rgba8();
    let (width, height) = image.dimensions();
    Ok((image.into_raw(), width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_decodes_to_a_square_icon_with_something_drawn() {
        for style in [
            TrayIconStyle::Auto,
            TrayIconStyle::Color,
            TrayIconStyle::Dark,
            TrayIconStyle::Light,
        ] {
            let (rgba, width, height) = decode(png_for(style)).unwrap();
            assert_eq!(width, height);
            assert!(rgba.iter().skip(3).step_by(4).any(|alpha| *alpha > 0));
        }
    }

    #[test]
    fn unknown_styles_fall_back_to_auto() {
        assert_eq!(TrayIconStyle::parse("AUTO"), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::parse("nonsense"), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::parse(" Color "), TrayIconStyle::Color);
    }
}
