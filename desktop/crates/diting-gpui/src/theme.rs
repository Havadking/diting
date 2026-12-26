//! 「谛听」浅色 / 深色 / 跟随系统设计 Token、内嵌字体注册与全局无损缩放。

use std::borrow::Cow;

use diting_core::ui_prefs::ThemeMode as DitingThemeMode;
use gpui_kit::component::theme::{Theme, ThemeMode as KitThemeMode};
use gpui_kit::*;

const FONT_SERIF: &[u8] = include_bytes!("../assets/fonts/diting-serif.woff2");
const FONT_MONO: &[u8] = include_bytes!("../assets/fonts/jetbrains-mono.woff2");

/// 注册内嵌离线字体（品牌衬线「谛听」+ 等宽数字 JetBrains Mono）。
pub fn register_embedded_fonts(cx: &App) {
    let fonts = vec![Cow::Borrowed(FONT_SERIF), Cow::Borrowed(FONT_MONO)];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("注册内嵌字体失败: {err}");
    }
}

/// 谛听语义色板（1:1 映射原 `desktop/src/styles/tokens.css`）。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct DitingPalette {
    pub is_dark: bool,
    /// 浮岛顶栏与卡片工作区外层柔和底板色
    pub canvas: Hsla,
    pub chrome: Hsla,
    pub side_bg: Hsla,
    pub bg: Hsla,
    pub card: Hsla,
    pub card_subtle: Hsla,
    pub card_hover: Hsla,
    pub quote_bg: Hsla,
    pub hover: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub ink: Hsla,
    pub ink_2: Hsla,
    pub ink_3: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub stock_red: Hsla,
    pub stock_red_soft: Hsla,
    pub ok: Hsla,
    pub ok_soft: Hsla,
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub sel: Hsla,
    pub new_glow: Hsla,
    pub new_border: Hsla,
    pub k_post_fg: Hsla,
    pub k_post_bg: Hsla,
    pub k_post_bd: Hsla,
    pub k_reply_fg: Hsla,
    pub k_reply_bg: Hsla,
    pub k_reply_bd: Hsla,
    pub k_repost_fg: Hsla,
    pub k_repost_bg: Hsla,
    pub k_repost_bd: Hsla,
    pub k_append_fg: Hsla,
    pub k_append_bg: Hsla,
    pub k_append_bd: Hsla,
}

impl DitingPalette {
    pub fn light() -> Self {
        Self {
            is_dark: false,
            canvas: rgb(0xe9edf3).into(),
            chrome: rgb(0xeff1f5).into(),
            side_bg: rgb(0xf6f7fa).into(),
            bg: rgb(0xf3f4f7).into(),
            card: rgb(0xffffff).into(),
            card_subtle: rgb(0xf8f9fc).into(),
            card_hover: rgb(0xfcfdff).into(),
            quote_bg: rgb(0xf4f6fa).into(),
            hover: rgba(0x0f172a0e).into(),
            line: rgba(0x0f172a15).into(),
            line_strong: rgba(0x0f172a26).into(),
            ink: rgb(0x181c24).into(),
            ink_2: rgb(0x4a5262).into(),
            ink_3: rgb(0x868e9e).into(),
            accent: rgb(0x1772b4).into(),
            accent_soft: rgb(0xe6f0f9).into(),
            stock_red: rgb(0xd9383a).into(),
            stock_red_soft: rgba(0xd9383a17).into(),
            ok: rgb(0x1ba784).into(),
            ok_soft: rgba(0x1ba7841f).into(),
            warn: rgb(0xd6a01d).into(),
            warn_soft: rgba(0xd6a01d24).into(),
            danger: rgb(0xe5484d).into(),
            danger_soft: rgba(0xe5484d1a).into(),
            sel: rgb(0xdbeafe).into(),
            new_glow: rgb(0xfff9e8).into(),
            new_border: rgba(0xe3a21a58).into(),
            k_post_fg: rgb(0x0b875b).into(),
            k_post_bg: rgba(0x0b875b1c).into(),
            k_post_bd: rgba(0x0b875b38).into(),
            k_reply_fg: rgb(0x1d5fd6).into(),
            k_reply_bg: rgba(0x1d5fd61a).into(),
            k_reply_bd: rgba(0x1d5fd638).into(),
            k_repost_fg: rgb(0xc26a0a).into(),
            k_repost_bg: rgba(0xc26a0a1c).into(),
            k_repost_bd: rgba(0xc26a0a38).into(),
            // 靛紫色系，与转发的琥珀色明确区分
            k_append_fg: rgb(0x7c4dff).into(),
            k_append_bg: rgba(0x7c4dff1a).into(),
            k_append_bd: rgba(0x7c4dff38).into(),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            canvas: rgb(0x0c0f15).into(),
            chrome: rgb(0x11141a).into(),
            side_bg: rgb(0x151921).into(),
            bg: rgb(0x12161e).into(),
            card: rgb(0x1a1f29).into(),
            card_subtle: rgb(0x141821).into(),
            card_hover: rgb(0x202633).into(),
            quote_bg: rgba(0xffffff0a).into(),
            hover: rgba(0xffffff11).into(),
            line: rgba(0xffffff15).into(),
            line_strong: rgba(0xffffff29).into(),
            ink: rgb(0xe8ebf1).into(),
            ink_2: rgb(0xb2b9c7).into(),
            ink_3: rgb(0x768094).into(),
            accent: rgb(0x5aa3e0).into(),
            accent_soft: rgb(0x1d2f42).into(),
            stock_red: rgb(0xf26161).into(),
            stock_red_soft: rgba(0xf2616126).into(),
            ok: rgb(0x3fc39e).into(),
            ok_soft: rgba(0x3fc39e26).into(),
            warn: rgb(0xe0b04a).into(),
            warn_soft: rgba(0xe0b04a29).into(),
            danger: rgb(0xf26161).into(),
            danger_soft: rgba(0xf2616124).into(),
            sel: rgb(0x243b55).into(),
            new_glow: rgb(0x272215).into(),
            new_border: rgba(0xe0b04a52).into(),
            k_post_fg: rgb(0x4fd39c).into(),
            k_post_bg: rgba(0x4fd39c24).into(),
            k_post_bd: rgba(0x4fd39c47).into(),
            k_reply_fg: rgb(0x7eb0ff).into(),
            k_reply_bg: rgba(0x7eb0ff24).into(),
            k_reply_bd: rgba(0x7eb0ff47).into(),
            k_repost_fg: rgb(0xf3aa58).into(),
            k_repost_bg: rgba(0xf3aa5824).into(),
            k_repost_bd: rgba(0xf3aa5847).into(),
            k_append_fg: rgb(0xb694ff).into(),
            k_append_bg: rgba(0xb694ff26).into(),
            k_append_bd: rgba(0xb694ff47).into(),
        }
    }

    pub fn for_mode(mode: DitingThemeMode, window: &Window) -> Self {
        let dark = match mode {
            DitingThemeMode::Dark => true,
            DitingThemeMode::Light => false,
            DitingThemeMode::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        if dark { Self::dark() } else { Self::light() }
    }

    pub fn kind_colors(&self, kind: &str) -> (Hsla, Hsla) {
        let (fg, bg, _) = self.kind_stamp_colors(kind);
        (fg, bg)
    }

    /// D3 柔和淡彩微印章三元组 `(文字色, 淡彩底色, 细描边色)`。
    pub fn kind_stamp_colors(&self, kind: &str) -> (Hsla, Hsla, Hsla) {
        match kind {
            "发帖" | "推文" => (self.k_post_fg, self.k_post_bg, self.k_post_bd),
            "评论" => (self.k_reply_fg, self.k_reply_bg, self.k_reply_bd),
            "转发" | "转推" => (self.k_repost_fg, self.k_repost_bg, self.k_repost_bd),
            "追加" => (self.k_append_fg, self.k_append_bg, self.k_append_bd),
            _ => (self.ink_2, self.hover, self.line),
        }
    }
}

/// 将用户主题模式同步到 `gpui-component` 全局 `Theme`（含股市红链接色）。
pub fn apply_kit_theme(mode: DitingThemeMode, window: &mut Window, cx: &mut App) {
    let dark = match mode {
        DitingThemeMode::Dark => true,
        DitingThemeMode::Light => false,
        DitingThemeMode::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    let kit_mode = if dark {
        KitThemeMode::Dark
    } else {
        KitThemeMode::Light
    };
    Theme::change(kit_mode, Some(window), cx);
    let palette = if dark {
        DitingPalette::dark()
    } else {
        DitingPalette::light()
    };
    let theme = Theme::global_mut(cx);
    theme.link = palette.stock_red;
    theme.link_hover = palette.stock_red.opacity(0.78);
    theme.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always;

    // 同步安装 TextView 默认样式，确保所有 Markdown 股票链接与搜索关键词醒目高亮
    let tv_style = gpui_kit::base::TextViewStyle::default()
        .with_foreground(palette.ink)
        .with_muted_foreground(palette.ink_2)
        .with_link(palette.stock_red)
        .with_link_hover(palette.stock_red.opacity(0.78))
        .with_selection(palette.sel)
        .with_border(palette.line)
        .with_inline_code(HighlightStyle {
            background_color: Some(palette.warn_soft),
            ..Default::default()
        })
        .with_dark(dark);
    gpui_kit::base::TextViewDefaults::new()
        .with_style(tv_style)
        .with_inherit_text_color(true)
        .install(cx);
}

/// 计算 UI 界面缩放系数（默认 `ui_zoom = 100`、`ui_font_size = 13` 时为 `1.0`）。
pub fn ui_scale(zoom_pct: u16, ui_font_size: u16) -> f32 {
    let zoom = zoom_pct.clamp(75, 150) as f32 / 100.0;
    let ui_ratio = diting_core::ui_prefs::clamp_ui_font_size(ui_font_size) as f32
        / diting_core::ui_prefs::UI_FONT_DEFAULT as f32;
    zoom * ui_ratio
}

/// 计算正文阅读字号（像素），受正文基准字号与整体缩放共同控制。
pub fn body_font_px(zoom_pct: u16, body_font_size: u16) -> f32 {
    let zoom = zoom_pct.clamp(75, 150) as f32 / 100.0;
    diting_core::ui_prefs::clamp_body_font_size(body_font_size) as f32 * zoom
}

/// 根据缩放百分比（75–150）与 UI 基准字号（11–20px）更新窗口 `rem_size` 与全局组件 `font_size`。
pub fn apply_window_typography(
    zoom_pct: u16,
    ui_font_size: u16,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = ui_scale(zoom_pct, ui_font_size);
    window.set_rem_size(px(16.0 * scale));
    let theme = Theme::global_mut(cx);
    theme.font_size = px(14.0 * scale);
    window.refresh();
}

/// 解析 `#RRGGBB` 十六进制颜色字符串。
pub fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok().map(|v| rgb(v).into())
    } else {
        None
    }
}
