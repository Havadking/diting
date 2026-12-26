//! 自定义无边框融合标题栏（客户区交互控件 + 空白区原生拖拽 + 右侧系统窗口控制按钮）。
//!
//! 关键说明：在 Windows 下，GPUI 的 `WindowControlArea::Drag` 会映射为 Win32 `HTCAPTION`，
//! 操作系统会拦截其内部所有鼠标点击用于拖拽窗口。因此不能将交互按钮和输入框包在 `Drag` 内，
//! 而是只把空白间隔区域标记为 `WindowControlArea::Drag`，确保所有功能按钮与输入框 100% 灵敏响应。

use std::collections::HashSet;

use diting_core::models::StatusPayload;
use diting_core::ui_prefs::{AppView, ThemeMode};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;

pub enum TopBarAction {
    SwitchView(AppView),
    ToggleRunning,
    ToggleKind(String),
    OpenDatePicker,
    ClearSearch,
    ToggleMarket,
    ToggleSound,
    ToggleDense,
    ToggleDefaultExpanded,
    ClearFeed,
    CycleTheme,
    ZoomOut,
    ZoomReset,
    ZoomIn,
    ToggleAlwaysOnTop,
    OpenSettings,
}

pub struct TopBarProps<'a> {
    pub active_view: AppView,
    pub status: &'a StatusPayload,
    pub search_input: &'a Entity<InputState>,
    pub search_active: bool,
    pub search_info: Option<String>,
    pub kind_off: &'a HashSet<String>,
    pub date_label: Option<String>,
    pub show_market: bool,
    pub sound_enabled: bool,
    pub dense: bool,
    pub default_expanded: bool,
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
    let on_v_feed = on_action.clone();
    let on_v_sum = on_action.clone();
    let on_v_mine = on_action.clone();
    let on_clear = on_action.clone();
    let on_date = on_action.clone();
    let on_market = on_action.clone();
    let on_sound = on_action.clone();
    let on_dense = on_action.clone();
    let on_exp = on_action.clone();
    let on_clr_feed = on_action.clone();
    let on_theme = on_action.clone();
    let on_zo = on_action.clone();
    let on_zr = on_action.clone();
    let on_zi = on_action.clone();
    let on_top = on_action.clone();
    let on_settings = on_action.clone();

    let status_dot = if props.status.running { p.ok } else { p.ink_3 };

    let mut kind_row = h_flex().gap_1().items_center().flex_shrink_0();
    for &(kind, short) in KIND_CHIPS {
        let active = !props.kind_off.contains(kind);
        let k_owned = kind.to_string();
        let on_k = on_action.clone();
        kind_row = kind_row.child(
            div()
                .id(SharedString::from(format!("kind-chip-{kind}")))
                .px(px(6.0))
                .py(px(2.0))
                .rounded_sm()
                .text_size(px(12.0))
                .cursor_pointer()
                .bg(if active {
                    p.accent_soft
                } else {
                    gpui_kit::transparent_black()
                })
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
            .px(px(5.5))
            .py(px(2.0))
            .rounded_sm()
            .text_size(px(12.0))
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

    // 右侧 Windows 原生窗口控制按钮（最小化 / 最大化 / 关闭）
    let win_controls = h_flex()
        .h_full()
        .items_center()
        .flex_shrink_0()
        .child(
            div()
                .id("win-ctrl-min")
                .w(px(36.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .window_control_area(WindowControlArea::Min)
                .child("─"),
        )
        .child(
            div()
                .id("win-ctrl-max")
                .w(px(36.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .window_control_area(WindowControlArea::Max)
                .child("□"),
        )
        .child(
            div()
                .id("win-ctrl-close")
                .w(px(36.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.danger).text_color(rgb(0xffffff)))
                .window_control_area(WindowControlArea::Close)
                .child("×"),
        );

    h_flex()
        .w_full()
        .h(px(38.0))
        .flex_shrink_0()
        .pl_3()
        .items_center()
        .gap_2()
        .bg(p.chrome)
        .border_b_1()
        .border_color(p.line)
        // 左侧：品牌字（可拖拽） + 演示徽章 + 启停监控按钮（客户区可点击）
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_shrink_0()
                .child(
                    div()
                        .h_full()
                        .flex()
                        .items_center()
                        .font_family("Diting Serif")
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(16.0))
                        .text_color(p.ink)
                        .window_control_area(WindowControlArea::Drag)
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
                )
                // 一级视图切换分段控件：动态 | 日报 | 我的
                .child(
                    h_flex()
                        .p_0p5()
                        .gap_0p5()
                        .rounded_md()
                        .bg(p.bg)
                        .border_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .id("nav-view-feed")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .bg(if props.active_view == AppView::Feed {
                                    p.card
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .text_color(if props.active_view == AppView::Feed {
                                    p.accent
                                } else {
                                    p.ink_2
                                })
                                .font_weight(if props.active_view == AppView::Feed {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .on_click(move |_, w, cx| {
                                    on_v_feed(TopBarAction::SwitchView(AppView::Feed), w, cx);
                                })
                                .child("动态"),
                        )
                        .child(
                            div()
                                .id("nav-view-summary")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .bg(if props.active_view == AppView::Summary {
                                    p.card
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .text_color(if props.active_view == AppView::Summary {
                                    p.accent
                                } else {
                                    p.ink_2
                                })
                                .font_weight(if props.active_view == AppView::Summary {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .on_click(move |_, w, cx| {
                                    on_v_sum(TopBarAction::SwitchView(AppView::Summary), w, cx);
                                })
                                .child("日报"),
                        )
                        .child(
                            div()
                                .id("nav-view-mine")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .bg(if props.active_view == AppView::Mine {
                                    p.card
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .text_color(if props.active_view == AppView::Mine {
                                    p.accent
                                } else {
                                    p.ink_2
                                })
                                .font_weight(if props.active_view == AppView::Mine {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .on_click(move |_, w, cx| {
                                    on_v_mine(TopBarAction::SwitchView(AppView::Mine), w, cx);
                                })
                                .child("我的"),
                        ),
                ),
        )
        // 中间：仅在「动态」视图下显示搜索框与类型/日期过滤（仅搜索框弹性缩放，避免高缩放下截断「日期」按钮）
        .when(props.active_view == AppView::Feed, |bar| {
            bar.child(
                h_flex()
                    .flex_1()
                    .min_w(px(220.0))
                    .max_w(px(360.0))
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(64.0))
                            .max_w(px(150.0))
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
                                .flex_shrink_0()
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
                    .child(kind_row)
                    .child(
                        div()
                            .id("topbar-date-btn")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded_sm()
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .bg(if props.date_label.is_some() {
                                p.accent_soft
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .text_color(if props.date_label.is_some() {
                                p.accent
                            } else {
                                p.ink_2
                            })
                            .hover(|s| s.bg(p.hover).text_color(p.ink))
                            .on_click(move |_, w, cx| {
                                on_date(TopBarAction::OpenDatePicker, w, cx);
                            })
                            .child(props.date_label.unwrap_or_else(|| "日期".to_string())),
                    ),
            )
        })
        // 中间弹性拖拽区：按住空白处可自由拖拽窗口、双击最大化
        .child(
            div()
                .flex_1()
                .min_w(px(8.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // 右侧：工具按钮（纯客户区，100% 可点击）
        .child(
            h_flex()
                .gap(px(2.0))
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
                    "btn-def-exp",
                    "展开".to_string(),
                    props.default_expanded,
                    Box::new(move |w, cx| on_exp(TopBarAction::ToggleDefaultExpanded, w, cx)),
                ))
                .child(make_tool_btn(
                    "btn-clear-feed",
                    "清空".to_string(),
                    false,
                    Box::new(move |w, cx| on_clr_feed(TopBarAction::ClearFeed, w, cx)),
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
                        .gap(px(2.0))
                        .px(px(4.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .id("btn-zoom-out")
                                .px(px(4.0))
                                .text_size(px(12.0))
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
                                .px(px(4.0))
                                .font_family("JetBrains Mono")
                                .text_size(px(12.0))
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
                                .px(px(4.0))
                                .text_size(px(12.0))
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
        )
        .child(win_controls)
        .into_any_element()
}
