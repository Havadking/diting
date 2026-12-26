//! 方案二（思源重衬线「谛听」+ 朱砂落款小印）+ 布局 C（模块三岛铺展、居中宽幅弹性搜索）自定义无边框融合标题栏。
//!
//! 关键说明：在 Windows 下，GPUI 的 `WindowControlArea::Drag` 会映射为 Win32 `HTCAPTION`，
//! 操作系统会拦截其内部所有鼠标点击用于拖拽窗口。因此仅将品牌字与空白间隔区标记为 `Drag`，
//! 确保所有浮岛交互按钮与输入框 100% 灵敏响应。

use std::collections::HashSet;

use diting_core::models::StatusPayload;
use diting_core::ui_prefs::{AppView, ThemeMode};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{ui_scale, DitingPalette};

#[allow(dead_code)]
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
    SetTheme(ThemeMode),
    ToggleDisplayPanel,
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
    pub ui_zoom: u16,
    pub ui_font_size: u16,
    pub body_font_size: u16,
    pub display_panel_open: bool,
    pub always_on_top: bool,
    pub is_maximized: bool,
    pub palette: &'a DitingPalette,
}

const KIND_STAMPS: &[(&str, &str)] = &[
    ("发帖", "帖"),
    ("评论", "评"),
    ("转发", "转"),
    ("追加", "追"),
];

fn icon_svg(icon: IconName, sz: Pixels, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .flex_shrink_0()
        .size(sz)
        .text_color(color)
}

fn v_sep(p: &DitingPalette) -> Div {
    div()
        .w(px(1.0))
        .h(px(15.0))
        .mx(px(2.0))
        .flex_shrink_0()
        .bg(p.line_strong)
}

pub fn render_title_bar(
    props: TopBarProps<'_>,
    on_action: impl Fn(TopBarAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let u_scale = ui_scale(props.ui_zoom, props.ui_font_size);

    let bar_h = px((50.0 * u_scale).clamp(44.0, 62.0));
    let island_h = px((36.0 * u_scale).clamp(32.0, 46.0));
    let ctl_h = px((26.0 * u_scale).clamp(24.0, 34.0));
    let stamp_sz = px((24.0 * u_scale).clamp(22.0, 32.0));
    let icon_sz = px((15.0 * u_scale).clamp(13.0, 19.0));
    let sm_icon_sz = px((13.5 * u_scale).clamp(12.0, 17.0));
    let win_icon_sz = px((11.5 * u_scale).clamp(10.0, 14.0));
    let btn_px = px((12.5 * u_scale).clamp(11.0, 18.0));
    let small_px = px((12.0 * u_scale).clamp(10.5, 17.0));
    let wordmark_h = (19.5 * u_scale).clamp(16.0, 26.0);
    let wordmark_w = wordmark_h * (207.1 / 100.0);
    let seal_sz = (11.5 * u_scale).clamp(10.0, 16.0);
    let seal_glyph_h = seal_sz * 0.68;
    let seal_glyph_w = seal_glyph_h * (93.7 / 100.0);
    let search_min_w = px((150.0 * u_scale).clamp(120.0, 200.0));
    let search_max_w = px((620.0 * u_scale).clamp(440.0, 740.0));

    let on_run = on_action.clone();
    let on_v_feed = on_action.clone();
    let on_v_sum = on_action.clone();
    let on_v_mine = on_action.clone();
    let on_clear = on_action.clone();
    let on_date = on_action.clone();
    let on_market = on_action.clone();
    let on_sound = on_action.clone();
    let on_top = on_action.clone();
    let on_display = on_action.clone();
    let on_settings = on_action.clone();

    let is_running = props.status.running;
    let status_dot = if is_running { p.ok } else { p.ink_3 };
    let run_tip = if is_running {
        "监控运行中（点击暂停）"
    } else {
        "监控已暂停（点击恢复）"
    };
    let display_active = props.display_panel_open
        || props.dense
        || props.default_expanded
        || props.ui_zoom != 100
        || props.ui_font_size != diting_core::ui_prefs::UI_FONT_DEFAULT
        || props.body_font_size != diting_core::ui_prefs::BODY_FONT_DEFAULT;

    // 1. 左侧区：方案二品牌字标（思源重衬线「谛听」+ 朱砂落款「闻」印，可拖拽）+ 演示徽章 + 监控状态胶囊 + 独立导航浮岛
    let brand_mark = h_flex()
        .h(island_h)
        .items_center()
        .flex_shrink_0()
        .window_control_area(WindowControlArea::Drag)
        .child(
            h_flex()
                .items_start()
                .gap(px((2.5 * u_scale).clamp(2.0, 4.0)))
                .child(
                    div().pt(px((1.0 * u_scale).clamp(0.5, 2.0))).child(
                        svg()
                            .path("brand/diting-wordmark.svg")
                            .flex_shrink_0()
                            .w(px(wordmark_w))
                            .h(px(wordmark_h))
                            .text_color(p.ink),
                    ),
                )
                .child(
                    div()
                        .w(px(seal_sz))
                        .h(px(seal_sz))
                        .mt(px((-0.8 * u_scale).clamp(-1.5, -0.5)))
                        .rounded(px((2.6 * u_scale).clamp(2.0, 4.0)))
                        .bg(p.stock_red)
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(
                            svg()
                                .path("brand/diting-seal-wen.svg")
                                .flex_shrink_0()
                                .w(px(seal_glyph_w))
                                .h(px(seal_glyph_h))
                                .text_color(rgb(0xffffff)),
                        ),
                ),
        );

    let make_nav_tab = |id: &'static str,
                        label: &'static str,
                        active: bool,
                        cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        div()
            .id(id)
            .h(ctl_h)
            .px(px(10.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(btn_px)
            .cursor_pointer()
            .bg(if active {
                p.accent_soft
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if active { p.accent } else { p.ink_2 })
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .hover(move |s| {
                if active {
                    s.bg(p.accent_soft)
                } else {
                    s.bg(p.hover).text_color(p.ink)
                }
            })
            .on_click(move |_, w, cx| cb(w, cx))
            .child(label)
    };

    let nav_island = h_flex()
        .h(island_h)
        .px(px(5.0))
        .gap(px(2.0))
        .items_center()
        .flex_shrink_0()
        .rounded(px(10.0))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .shadow_xs()
        .child(make_nav_tab(
            "nav-view-feed",
            "动态",
            props.active_view == AppView::Feed,
            Box::new(move |w, cx| on_v_feed(TopBarAction::SwitchView(AppView::Feed), w, cx)),
        ))
        .child(make_nav_tab(
            "nav-view-summary",
            "日报",
            props.active_view == AppView::Summary,
            Box::new(move |w, cx| on_v_sum(TopBarAction::SwitchView(AppView::Summary), w, cx)),
        ))
        .child(make_nav_tab(
            "nav-view-mine",
            "我的",
            props.active_view == AppView::Mine,
            Box::new(move |w, cx| on_v_mine(TopBarAction::SwitchView(AppView::Mine), w, cx)),
        ));

    let left_group = h_flex()
        .gap(px(8.0))
        .items_center()
        .flex_shrink_0()
        .child(brand_mark)
        .when(props.status.mode == "mock", |el| {
            el.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(5.0))
                    .bg(p.warn_soft)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.warn)
                    .child("演示"),
            )
        })
        .child(
            h_flex()
                .id("topbar-toggle-run")
                .gap(px(6.0))
                .h(px((26.0 * u_scale).clamp(22.0, 34.0)))
                .px(px(10.0))
                .rounded_full()
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .shadow_xs()
                .items_center()
                .cursor_pointer()
                .hover(|s| s.bg(p.card_hover).border_color(p.line_strong))
                .tooltip(move |w, cx| Tooltip::new(run_tip).build(w, cx))
                .on_click(move |_, w, cx| on_run(TopBarAction::ToggleRunning, w, cx))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(status_dot)
                        .when(props.status.running, |d| {
                            d.border_1().border_color(p.ok_soft)
                        }),
                )
                .child(
                    div()
                        .text_size(small_px)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.ink_2)
                        .child(if props.status.running { "监控中" } else { "已暂停" }),
                ),
        )
        .child(nav_island);

    // 2. 中央独立宽幅搜索浮岛（仅动态视图展示，优先吸收中间冗余留白，同时两侧保留对称拖拽区）
    let search_island = h_flex()
        .w_full()
        .flex_shrink(1.0)
        .min_w(search_min_w)
        .max_w(search_max_w)
        .h(island_h)
        .px(px(10.0))
        .gap(px(7.0))
        .items_center()
        .rounded(px(10.0))
        .bg(p.card)
        .border_1()
        .border_color(if props.search_active {
            p.accent.opacity(0.45)
        } else {
            p.line
        })
        .shadow_xs()
        .child(icon_svg(
            IconName::Search,
            sm_icon_sz,
            if props.search_active { p.accent } else { p.ink_3 },
        ))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(props.search_input)
                    .xsmall()
                    .appearance(false)
                    .bordered(false),
            ),
        )
        .when_some(props.search_info, |el, info| {
            el.child(
                div()
                    .font_family("JetBrains Mono")
                    .text_size(px(11.0))
                    .text_color(p.accent)
                    .flex_shrink_0()
                    .child(info),
            )
        })
        .when(props.search_active, |el| {
            el.child(
                div()
                    .id("topbar-clear-search")
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(|s| s.bg(p.hover))
                    .tooltip(|w, cx| Tooltip::new("清空搜索").build(w, cx))
                    .on_click(move |_, w, cx| {
                        on_clear(TopBarAction::ClearSearch, w, cx);
                    })
                    .child(icon_svg(IconName::X, px(12.0), p.ink_3)),
            )
        });

    // 3. 右侧筛选浮岛（D3 柔和淡彩微印章 + 日期，仅动态视图展示）
    let mut d3_stamps = h_flex().gap(px(4.0)).items_center().flex_shrink_0();
    for &(kind, short) in KIND_STAMPS {
        let active = !props.kind_off.contains(kind);
        let (kfg, kbg, kbd) = p.kind_stamp_colors(kind);
        let k_owned = kind.to_string();
        let on_k = on_action.clone();
        let tip_txt = if active {
            format!("{kind}：显示中（点击隐藏）")
        } else {
            format!("{kind}：已隐藏（点击显示）")
        };

        d3_stamps = d3_stamps.child(
            div()
                .id(SharedString::from(format!("kind-stamp-{kind}")))
                .w(stamp_sz)
                .h(stamp_sz)
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if active { kbd } else { p.line })
                .bg(if active {
                    kbg
                } else {
                    gpui_kit::transparent_black()
                })
                .text_size(small_px)
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { kfg } else { p.ink_3 })
                .when(!active, |d| d.opacity(0.65))
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s.opacity(0.86)
                    } else {
                        s.opacity(1.0)
                            .border_color(p.line_strong)
                            .text_color(p.ink_2)
                    }
                })
                .tooltip(move |w, cx| Tooltip::new(tip_txt.clone()).build(w, cx))
                .on_click(move |_, w, cx| on_k(TopBarAction::ToggleKind(k_owned.clone()), w, cx))
                .child(short),
        );
    }

    let date_active = props.date_label.is_some();
    let date_text = props.date_label.unwrap_or_else(|| "日期".to_string());
    let date_btn = h_flex()
        .id("topbar-date-btn")
        .h(ctl_h)
        .px(px(9.0))
        .gap(px(5.0))
        .rounded(px(7.0))
        .items_center()
        .flex_shrink_0()
        .cursor_pointer()
        .bg(if date_active {
            p.accent_soft
        } else {
            gpui_kit::transparent_black()
        })
        .text_size(small_px)
        .font_weight(FontWeight::MEDIUM)
        .text_color(if date_active { p.accent } else { p.ink_2 })
        .hover(move |s| {
            if date_active {
                s.bg(p.accent_soft)
            } else {
                s.bg(p.hover).text_color(p.ink)
            }
        })
        .tooltip(|w, cx| Tooltip::new("按日期查看历史动态").build(w, cx))
        .on_click(move |_, w, cx| on_date(TopBarAction::OpenDatePicker, w, cx))
        .child(icon_svg(
            IconName::Calendar,
            sm_icon_sz,
            if date_active { p.accent } else { p.ink_2 },
        ))
        .child(date_text);

    let filter_island = h_flex()
        .h(island_h)
        .px(px(6.0))
        .gap(px(5.0))
        .items_center()
        .flex_shrink_0()
        .rounded(px(10.0))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .shadow_xs()
        .child(d3_stamps)
        .child(v_sep(p))
        .child(date_btn);

    // 3. 右侧工具浮岛（纯图标 + 原生悬停 Tooltip）
    let icon_btn_sz = px((28.0 * u_scale).clamp(26.0, 36.0));
    let make_icon_btn = |id: &'static str,
                         icon: IconName,
                         tip: &'static str,
                         active: bool,
                         cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        let fg = if active { p.accent } else { p.ink_2 };
        div()
            .id(id)
            .w(icon_btn_sz)
            .h(icon_btn_sz)
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if active {
                p.accent_soft
            } else {
                gpui_kit::transparent_black()
            })
            .hover(move |s| {
                if active {
                    s.bg(p.accent_soft)
                } else {
                    s.bg(p.hover)
                }
            })
            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
            .on_click(move |_, w, cx| cb(w, cx))
            .child(icon_svg(icon, icon_sz, fg))
    };

    let right_dock = h_flex()
        .h(island_h)
        .px(px(4.0))
        .gap(px(2.0))
        .items_center()
        .flex_shrink_0()
        .rounded(px(10.0))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .shadow_xs()
        .child(make_icon_btn(
            "btn-market",
            IconName::ChartLine,
            if props.show_market {
                "大盘行情条：已开启（点击隐藏）"
            } else {
                "大盘行情条：已隐藏（点击显示）"
            },
            props.show_market,
            Box::new(move |w, cx| on_market(TopBarAction::ToggleMarket, w, cx)),
        ))
        .child(make_icon_btn(
            "btn-sound",
            if props.sound_enabled {
                IconName::Volume2
            } else {
                IconName::VolumeX
            },
            if props.sound_enabled {
                "声音提示：开启（点击静音）"
            } else {
                "声音提示：静音（点击开启）"
            },
            props.sound_enabled,
            Box::new(move |w, cx| on_sound(TopBarAction::ToggleSound, w, cx)),
        ))
        .child(make_icon_btn(
            "btn-pin",
            IconName::Pin,
            if props.always_on_top {
                "窗口置顶：已开启（点击取消）"
            } else {
                "窗口置顶"
            },
            props.always_on_top,
            Box::new(move |w, cx| on_top(TopBarAction::ToggleAlwaysOnTop, w, cx)),
        ))
        .child(v_sep(p))
        .child(make_icon_btn(
            "btn-display-panel",
            IconName::SlidersHorizontal,
            "显示、排版、字号、主题与清空",
            display_active,
            Box::new(move |w, cx| on_display(TopBarAction::ToggleDisplayPanel, w, cx)),
        ))
        .child(make_icon_btn(
            "btn-settings",
            IconName::Settings,
            "设置",
            false,
            Box::new(move |w, cx| on_settings(TopBarAction::OpenSettings, w, cx)),
        ));

    // 4. 最右侧 Windows 原生矢量窗口控制按钮（最小化 / 最大化或还原 / 关闭）
    let win_btn_sz = px((32.0 * u_scale).clamp(28.0, 38.0));
    let win_controls = h_flex()
        .h(island_h)
        .gap(px(2.0))
        .pr(px(4.0))
        .items_center()
        .flex_shrink_0()
        .child(
            div()
                .id("win-ctrl-min")
                .w(win_btn_sz)
                .h(win_btn_sz)
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .window_control_area(WindowControlArea::Min)
                .child(Icon::new(IconName::WindowMinimize).size(win_icon_sz)),
        )
        .child(
            div()
                .id("win-ctrl-max")
                .w(win_btn_sz)
                .h(win_btn_sz)
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .window_control_area(WindowControlArea::Max)
                .child(
                    Icon::new(if props.is_maximized {
                        IconName::WindowRestore
                    } else {
                        IconName::WindowMaximize
                    })
                    .size(win_icon_sz),
                ),
        )
        .child(
            div()
                .id("win-ctrl-close")
                .w(win_btn_sz)
                .h(win_btn_sz)
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.ink_2)
                .hover(|s| s.bg(rgb(0xe81123)).text_color(rgb(0xffffff)))
                .window_control_area(WindowControlArea::Close)
                .child(Icon::new(IconName::WindowClose).size(win_icon_sz)),
        );

    let is_feed = props.active_view == AppView::Feed;
    let right_group = h_flex()
        .gap(px(8.0))
        .items_center()
        .flex_shrink_0()
        .when(is_feed, |el| el.child(filter_island))
        .child(right_dock)
        .child(win_controls);

    let bar = h_flex()
        .w_full()
        .h(bar_h)
        .flex_shrink_0()
        .pl(px(14.0))
        .pr(px(6.0))
        .py(px(6.0))
        .items_center()
        .bg(p.canvas)
        .child(left_group);

    if is_feed {
        bar.child(
            div()
                .flex_1()
                .min_w(px(14.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(search_island)
        .child(
            div()
                .flex_1()
                .min_w(px(14.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(right_group)
        .into_any_element()
    } else {
        bar.child(
            div()
                .flex_1()
                .min_w(px(16.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(right_group)
        .into_any_element()
    }
}
