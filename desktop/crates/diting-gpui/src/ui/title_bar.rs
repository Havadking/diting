//! 自定义无边框融合标题栏（集成品牌字、运行状态、搜索框、类型过滤与快捷操作）。

use std::collections::HashSet;

use diting_core::models::StatusPayload;
use diting_core::ui_prefs::ThemeMode;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;

pub enum TopBarAction {
    ToggleRunning,
    ToggleKind(String),
    ClearSearch,
    ToggleMarket,
    ToggleSound,
    ToggleDense,
    CycleTheme,
    ZoomOut,
    ZoomReset,
    ZoomIn,
    ToggleAlwaysOnTop,
    OpenSettings,
}

pub struct TopBarProps<'a> {
    pub status: &'a StatusPayload,
    pub search_input: &'a Entity<InputState>,
    pub search_active: bool,
    pub search_info: Option<String>,
    pub kind_off: &'a HashSet<String>,
    pub show_market: bool,
    pub sound_enabled: bool,
    pub dense: bool,
    pub theme_mode: ThemeMode,
    pub ui_zoom: u16,
    pub always_on_top: bool,
    pub palette: &'a DitingPalette,
}

const KIND_CHIPS: &[(&str, &str)] = &[
    ("发帖", "帖"),
    ("评论", "评"),
    ("转发", "转"),
    ("追加", "追"),
];

pub fn render_title_bar(
    props: TopBarProps<'_>,
    on_action: impl Fn(TopBarAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_run = on_action.clone();
    let on_clear = on_action.clone();
    let on_market = on_action.clone();
    let on_sound = on_action.clone();
    let on_dense = on_action.clone();
    let on_theme = on_action.clone();
    let on_zo = on_action.clone();
    let on_zr = on_action.clone();
    let on_zi = on_action.clone();
    let on_top = on_action.clone();
    let on_settings = on_action.clone();

    let status_dot = if props.status.running { p.ok } else { p.ink_3 };

    let mut kind_row = h_flex().gap_1().items_center();
    for &(kind, short) in KIND_CHIPS {
        let active = !props.kind_off.contains(kind);
        let k_owned = kind.to_string();
        let on_k = on_action.clone();
        kind_row = kind_row.child(
            div()
                .id(SharedString::from(format!("kind-chip-{kind}")))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .bg(if active { p.accent_soft } else { gpui_kit::transparent_black() })
                .text_color(if active { p.accent } else { p.ink_3 })
                .hover(|s| s.bg(p.hover))
                .on_click(move |_, w, cx| on_k(TopBarAction::ToggleKind(k_owned.clone()), w, cx))
                .child(short),
        );
    }

    let make_tool_btn = |id: &'static str,
                         label: String,
                         active: bool,
                         cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        div()
            .id(id)
            .px_2()
            .py_0p5()
            .rounded_sm()
            .text_xs()
            .cursor_pointer()
            .bg(if active {
                p.accent_soft
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if active { p.accent } else { p.ink_2 })
            .hover(|s| s.bg(p.hover).text_color(p.ink))
            .on_click(move |_, w, cx| cb(w, cx))
            .child(label)
    };

    TitleBar::new()
        .bg(p.chrome)
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_between()
                .gap_3()
                .pr_2()
                // 左侧：品牌字 + 状态灯 + 启停按钮
                .child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .font_family("Diting Serif")
                                .font_weight(FontWeight::BOLD)
                                .text_base()
                                .text_color(p.ink)
                                .child("谛听"),
                        )
                        .when(props.status.mode == "mock", |el| {
                            el.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(p.warn_soft)
                                    .text_xs()
                                    .text_color(p.warn)
                                    .child("演示"),
                            )
                        })
                        .child(
                            h_flex()
                                .id("topbar-toggle-run")
                                .gap_1p5()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.card)
                                .border_1()
                                .border_color(p.line)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .on_click(move |_, w, cx| on_run(TopBarAction::ToggleRunning, w, cx))
                                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(status_dot))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .child(if props.status.running { "监控中" } else { "已暂停" }),
                                ),
                        ),
                )
                // 中间：搜索框 + 筛选 chips
                .child(
                    h_flex()
                        .flex_1()
                        .max_w(px(440.0))
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(140.0))
                                .child(Input::new(props.search_input).small()),
                        )
                        .when(props.search_active, |el| {
                            el.child(
                                div()
                                    .id("topbar-clear-search")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(p.ink_3)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover).text_color(p.ink))
                                    .on_click(move |_, w, cx| {
                                        on_clear(TopBarAction::ClearSearch, w, cx);
                                    })
                                    .child("清除"),
                            )
                        })
                        .when_some(props.search_info, |el, info| {
                            el.child(
                                div()
                                    .font_family("JetBrains Mono")
                                    .text_xs()
                                    .text_color(p.ink_3)
                                    .flex_shrink_0()
                                    .child(info),
                            )
                        })
                        .child(kind_row),
                )
                // 右侧：工具按钮
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .flex_shrink_0()
                        .child(make_tool_btn(
                            "btn-market",
                            "大盘".to_string(),
                            props.show_market,
                            Box::new(move |w, cx| on_market(TopBarAction::ToggleMarket, w, cx)),
                        ))
                        .child(make_tool_btn(
                            "btn-sound",
                            if props.sound_enabled { "声音" } else { "静音" }.to_string(),
                            props.sound_enabled,
                            Box::new(move |w, cx| on_sound(TopBarAction::ToggleSound, w, cx)),
                        ))
                        .child(make_tool_btn(
                            "btn-dense",
                            "紧凑".to_string(),
                            props.dense,
                            Box::new(move |w, cx| on_dense(TopBarAction::ToggleDense, w, cx)),
                        ))
                        .child(make_tool_btn(
                            "btn-theme",
                            props.theme_mode.label().to_string(),
                            false,
                            Box::new(move |w, cx| on_theme(TopBarAction::CycleTheme, w, cx)),
                        ))
                        .child(make_tool_btn(
                            "btn-pin",
                            "置顶".to_string(),
                            props.always_on_top,
                            Box::new(move |w, cx| on_top(TopBarAction::ToggleAlwaysOnTop, w, cx)),
                        ))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_0p5()
                                .px_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(p.line)
                                .child(
                                    div()
                                        .id("btn-zoom-out")
                                        .px_1()
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(p.ink))
                                        .on_click(move |_, w, cx| {
                                            on_zo(TopBarAction::ZoomOut, w, cx);
                                        })
                                        .child("−"),
                                )
                                .child(
                                    div()
                                        .id("btn-zoom-reset")
                                        .px_1()
                                        .font_family("JetBrains Mono")
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .cursor_pointer()
                                        .on_click(move |_, w, cx| {
                                            on_zr(TopBarAction::ZoomReset, w, cx);
                                        })
                                        .child(format!("{}%", props.ui_zoom)),
                                )
                                .child(
                                    div()
                                        .id("btn-zoom-in")
                                        .px_1()
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(p.ink))
                                        .on_click(move |_, w, cx| {
                                            on_zi(TopBarAction::ZoomIn, w, cx);
                                        })
                                        .child("+"),
                                ),
                        )
                        .child(make_tool_btn(
                            "btn-settings",
                            "设置".to_string(),
                            false,
                            Box::new(move |w, cx| on_settings(TopBarAction::OpenSettings, w, cx)),
                        )),
                ),
        )
        .into_any_element()
}
