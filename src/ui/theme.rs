//! Palette and DPI helpers for the dark UI with soft red accent.

pub const BG: u32 = 0xFF0E0E10;
pub const PANEL: u32 = 0xFF151518;
pub const CARD: u32 = 0xFF1E1E23;
pub const CARD_HOVER: u32 = 0xFF24242B;
pub const ROW_ACTIVE: u32 = 0xFF2A1C1E;
pub const TEXT: u32 = 0xFFFFFFFF;
pub const TEXT_DIM: u32 = 0xFFAEAEB9;
pub const ACCENT: u32 = 0xFFFF8A8A;
pub const ACCENT_HOVER: u32 = 0xFFFFA3A3;
pub const ACCENT_PRESSED: u32 = 0xFFF07474;
pub const ON_ACCENT: u32 = 0xFFFFFFFF;
pub const LIKE_OFF: u32 = 0xFF6B6B75;
pub const ERROR: u32 = 0xFFFF5C5C;
pub const SUCCESS: u32 = 0xFF3FCF7A;
pub const BORDER: u32 = 0x33FFFFFF;
/// Logo tile background: black on the dark theme (a light theme would use white).
pub const LOGO_BG: u32 = 0xFF000000;
/// Logo burst colour — the red from `ym.ico` itself (black tile + icon's red burst).
pub const LOGO_SUN: u32 = 0xFFE53B37;

/// Linear blend between two ARGB colors: `t = 0` → `a`, `t = 1` → `b`.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |shift: u32| -> u32 {
        let ca = ((a >> shift) & 0xFF) as f32;
        let cb = ((b >> shift) & 0xFF) as f32;
        ((ca + (cb - ca) * t).round() as u32) & 0xFF
    };
    (ch(24) << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Scales a 96-DPI pixel value to the given DPI.
pub fn s(px: i32, dpi: u32) -> i32 {
    (px as f64 * dpi as f64 / 96.0).round() as i32
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_soft_red_and_white() {
        assert_eq!(
            (ACCENT, ACCENT_HOVER, ACCENT_PRESSED, ON_ACCENT),
            (0xFFFF8A8A, 0xFFFFA3A3, 0xFFF07474, 0xFFFFFFFF)
        );
        assert_eq!((BG, TEXT), (0xFF0E0E10, 0xFFFFFFFF));
    }

    #[test]
    fn text_dim_is_light_enough_for_small_labels() {
        // Secondary labels must stay readable on CARD/BG: at least 0xAE on every channel.
        let r = (TEXT_DIM >> 16) & 0xFF;
        let g = (TEXT_DIM >> 8) & 0xFF;
        let b = TEXT_DIM & 0xFF;
        assert!(r >= 0xAE && g >= 0xAE && b >= 0xB0, "TEXT_DIM is too dark: {TEXT_DIM:08X}");
        assert!(r <= 0xC0, "TEXT_DIM must stay dimmer than TEXT");
    }

    #[test]
    fn mix_blends_argb_channels() {
        assert_eq!(mix(theme_a(), theme_b(), 0.0), theme_a());
        assert_eq!(mix(theme_a(), theme_b(), 1.0), theme_b());
        assert_eq!(mix(0xFF000000, 0xFFFFFFFF, 0.5), 0xFF808080);
        assert_eq!(mix(0xFF000000, 0xFFFFFFFF, 2.0), 0xFFFFFFFF);
    }

    fn theme_a() -> u32 {
        0xFF102030
    }
    fn theme_b() -> u32 {
        0xFFA0B0C0
    }

    #[test]
    fn s_scales_with_dpi() {
        assert_eq!(s(100, 96), 100);
        assert_eq!(s(100, 120), 125);
        assert_eq!(s(232, 120), 290);
        assert_eq!(s(0, 120), 0);
    }
}
