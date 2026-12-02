//! Obsidian Black & Frosted White Acrylic Glass design system for Voice Overlay.

use gpui::{rgba, Hsla};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[inline]
pub fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

#[inline]
pub fn hexa(argb: u32) -> Hsla {
    rgba(argb).into()
}

#[derive(Clone, Copy)]
pub struct ThemeColors {
    pub bg_window: Hsla,
    pub bg_header: Hsla,
    pub bg_panel: Hsla,
    pub bg_glass: Hsla,
    pub bg_glass_hover: Hsla,
    pub bg_glass_active: Hsla,
    pub bg_inset: Hsla,
    pub bg_pill: Hsla,

    pub border_glass: Hsla,
    pub border_strong: Hsla,
    pub border_accent: Hsla,

    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub text_subtle: Hsla,
    pub text_on_accent: Hsla,

    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,

    pub keycap_bg: Hsla,
    pub keycap_border: Hsla,

    pub status_ok: Hsla,
    pub status_busy: Hsla,
    pub status_warn: Hsla,
    pub status_err: Hsla,

    pub shadow: Hsla,
    pub danger_hover: Hsla,
    pub picker_scrim: Hsla,
    pub picker_fill: Hsla,
}

impl ThemeColors {
    pub fn for_mode(mode: ThemeMode) -> Self {
        Self::for_mode_with_opacity(mode, 86)
    }

    pub fn for_mode_with_opacity(mode: ThemeMode, opacity_pct: u8) -> Self {
        let clamped = opacity_pct.clamp(30, 96) as u32;
        let alpha = (clamped * 255) / 100;
        let sub_alpha = ((clamped.saturating_sub(12)) * 255) / 100;

        match mode {
            ThemeMode::Dark => Self {
                bg_window: hexa(0x030305d4),
                bg_header: hexa(0x060609ba),
                bg_panel: hexa((0x050608 << 8) | alpha),
                bg_glass: hexa((0xffffff << 8) | 0x0e),
                bg_glass_hover: hexa(0xffffff18),
                bg_glass_active: hexa(0xa8e6c01f),
                bg_inset: hexa((0x000000 << 8) | sub_alpha.max(0x45)),
                bg_pill: hexa(0xffffff14),

                border_glass: hexa(0xffffff22),
                border_strong: hexa(0xffffff36),
                border_accent: hexa(0xa8e6c066),

                text_primary: hex(0xf5f7f6),
                text_secondary: hex(0xc8d4ce),
                text_muted: hex(0x9aa9a1),
                text_subtle: hex(0x6c7c74),
                text_on_accent: hex(0x02120a),

                accent: hex(0xa8e6c0),
                accent_hover: hex(0xc6f4d6),
                accent_soft: hexa(0xa8e6c024),

                keycap_bg: hexa(0xffffff14),
                keycap_border: hexa(0xffffff28),

                status_ok: hex(0x5eead4),
                status_busy: hex(0xfbbf24),
                status_warn: hex(0xf59e0b),
                status_err: hex(0xfb7185),

                shadow: hexa(0x00000099),
                danger_hover: hexa(0xfb718535),
                picker_scrim: hexa(0x02030599),
                picker_fill: hexa(0xa8e6c026),
            },
            ThemeMode::Light => Self {
                bg_window: hexa(0xf8fbfae4),
                bg_header: hexa(0xffffffcf),
                bg_panel: hexa((0xf9fbfa << 8) | alpha),
                bg_glass: hexa(0x0c1a140d),
                bg_glass_hover: hexa(0x0c1a1418),
                bg_glass_active: hexa(0x1f6b4f1a),
                bg_inset: hexa((0xeaf0ed << 8) | sub_alpha.max(0x66)),
                bg_pill: hexa(0x0c1a1412),

                border_glass: hexa(0x0c1a1420),
                border_strong: hexa(0x0c1a1438),
                border_accent: hexa(0x1f6b4f77),

                text_primary: hex(0x111f19),
                text_secondary: hex(0x2f463c),
                text_muted: hex(0x4a6258),
                text_subtle: hex(0x6b8378),
                text_on_accent: hex(0xffffff),

                accent: hex(0x1f6b4f),
                accent_hover: hex(0x298660),
                accent_soft: hexa(0x1f6b4f1a),

                keycap_bg: hexa(0x0c1a1412),
                keycap_border: hexa(0x0c1a1428),

                status_ok: hex(0x15803d),
                status_busy: hex(0xd97706),
                status_warn: hex(0xb45309),
                status_err: hex(0xe11d48),

                shadow: hexa(0x00000038),
                danger_hover: hexa(0xe11d4828),
                picker_scrim: hexa(0x0c1a1466),
                picker_fill: hexa(0x1f6b4f26),
            },
        }
    }
}
