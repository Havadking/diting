//! 一期核心设置弹窗：监控用户管理 + 基础监控/提示音/桌面设置。

use diting_core::engine::sound::SOUNDS;
use diting_core::models::{AppConfig, DesktopSettings, UserConfig, UserSource, WatchPriority};
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{parse_hex_color, DitingPalette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Users,
    General,
}

pub enum SettingsAction {
    Close,
    SwitchTab(SettingsTab),
    SetAddSource(UserSource),
    ProbeNewUser,
    AddUser,
    ToggleUserMute(UserSource, String, bool),
    ToggleUserHidden(UserSource, String, bool),
    ToggleUserAppends(UserSource, String, bool),
    CycleUserPriority(UserSource, String, WatchPriority),
    DeleteUser(UserSource, String),
    AdjustPollInterval(i64),
    ToggleMonitorPosts,
    ToggleMonitorReplies,
    ToggleNotify,
    ToggleSound,
    SelectDefaultSound(String),
    PreviewSound(String),
    ToggleAlwaysOnTop,
    ToggleCloseToTray,
    ToggleAutostart,
    TestToast,
    TestTts,
}

pub struct SettingsProps<'a> {
    pub tab: SettingsTab,
    pub users: &'a [UserConfig],
    pub config: &'a AppConfig,
    pub desktop: &'a DesktopSettings,
    pub add_uid_input: &'a Entity<InputState>,
    pub add_name_input: &'a Entity<InputState>,
    pub add_source: UserSource,
    pub probe_busy: bool,
    pub status_hint: Option<&'a str>,
    pub palette: &'a DitingPalette,
}

fn priority_label(p: WatchPriority) -> &'static str {
    match p {
        WatchPriority::High => "高",
        WatchPriority::Normal => "中",
        WatchPriority::Low => "低",
    }
}

fn next_priority(p: WatchPriority) -> WatchPriority {
    match p {
        WatchPriority::Normal => WatchPriority::High,
        WatchPriority::High => WatchPriority::Low,
        WatchPriority::Low => WatchPriority::Normal,
    }
}

pub fn render_settings_modal(
    props: SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_bg = on_action.clone();
    let on_close = on_action.clone();
    let on_tab_u = on_action.clone();
    let on_tab_g = on_action.clone();

    let header = h_flex()
        .w_full()
        .px_4()
        .py_3()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child("设置"),
                )
                .child(
                    div()
                        .id("set-tab-users")
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .bg(if props.tab == SettingsTab::Users {
                            p.accent_soft
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_color(if props.tab == SettingsTab::Users {
                            p.accent
                        } else {
                            p.ink_2
                        })
                        .on_click(move |_, w, cx| {
                            on_tab_u(SettingsAction::SwitchTab(SettingsTab::Users), w, cx);
                        })
                        .child(format!("监控用户 ({})", props.users.len())),
                )
                .child(
                    div()
                        .id("set-tab-general")
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .bg(if props.tab == SettingsTab::General {
                            p.accent_soft
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_color(if props.tab == SettingsTab::General {
                            p.accent
                        } else {
                            p.ink_2
                        })
                        .on_click(move |_, w, cx| {
                            on_tab_g(SettingsAction::SwitchTab(SettingsTab::General), w, cx);
                        })
                        .child("监控与桌面"),
                ),
        )
        .child(
            Button::new("set-close")
                .ghost()
                .small()
                .label("关闭")
                .on_click(move |_, w, cx| on_close(SettingsAction::Close, w, cx)),
        );

    let body = match props.tab {
        SettingsTab::Users => render_users_tab(&props, on_action.clone()),
        SettingsTab::General => render_general_tab(&props, on_action.clone()),
    };

    div()
        .id("settings-modal-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x090b1099))
        .flex()
        .items_center()
        .justify_center()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            on_bg(SettingsAction::Close, w, cx);
        })
        .child(
            v_flex()
                .w(px(720.0))
                .max_w(px(760.0))
                .h(px(560.0))
                .max_h(px(620.0))
                .rounded_xl()
                .bg(p.card)
                .border_1()
                .border_color(p.line_strong)
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(header)
                .when_some(props.status_hint, |el, msg| {
                    el.child(
                        div()
                            .w_full()
                            .px_4()
                            .py_1p5()
                            .bg(p.accent_soft)
                            .text_xs()
                            .text_color(p.accent)
                            .child(msg.to_string()),
                    )
                })
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .p_4()
                        .child(body),
                ),
        )
        .into_any_element()
}

fn render_users_tab(
    props: &SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_guba = on_action.clone();
    let on_ths = on_action.clone();
    let on_probe = on_action.clone();
    let on_add = on_action.clone();

    let add_bar = v_flex()
        .w_full()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(p.bg)
        .border_1()
        .border_color(p.line)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .id("add-src-guba")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .text_xs()
                        .cursor_pointer()
                        .bg(if props.add_source == UserSource::Guba {
                            p.accent_soft
                        } else {
                            p.card
                        })
                        .text_color(if props.add_source == UserSource::Guba {
                            p.accent
                        } else {
                            p.ink_2
                        })
                        .on_click(move |_, w, cx| {
                            on_guba(SettingsAction::SetAddSource(UserSource::Guba), w, cx);
                        })
                        .child("股吧"),
                )
                .child(
                    div()
                        .id("add-src-ths")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .text_xs()
                        .cursor_pointer()
                        .bg(if props.add_source == UserSource::Ths {
                            p.accent_soft
                        } else {
                            p.card
                        })
                        .text_color(if props.add_source == UserSource::Ths {
                            p.accent
                        } else {
                            p.ink_2
                        })
                        .on_click(move |_, w, cx| {
                            on_ths(SettingsAction::SetAddSource(UserSource::Ths), w, cx);
                        })
                        .child("同花顺"),
                )
                .child(div().flex_1().child(Input::new(props.add_uid_input).small()))
                .child(
                    Button::new("btn-probe-user")
                        .secondary()
                        .small()
                        .label(if props.probe_busy { "探测中…" } else { "探测昵称" })
                        .on_click(move |_, w, cx| on_probe(SettingsAction::ProbeNewUser, w, cx)),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().child(Input::new(props.add_name_input).small()))
                .child(
                    Button::new("btn-add-user")
                        .primary()
                        .small()
                        .label("添加监控")
                        .on_click(move |_, w, cx| on_add(SettingsAction::AddUser, w, cx)),
                ),
        );

    let mut rows = v_flex().w_full().gap_2().child(add_bar);

    for u in props.users {
        let dot = u
            .color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(p.accent);
        let src = u.source;
        let uid = u.uid.clone();
        let on_mute = on_action.clone();
        let on_hid = on_action.clone();
        let on_app = on_action.clone();
        let on_prio = on_action.clone();
        let on_del = on_action.clone();

        let uid_m = uid.clone();
        let uid_h = uid.clone();
        let uid_a = uid.clone();
        let uid_p = uid.clone();
        let uid_d = uid.clone();
        let cur_mute = u.mute;
        let cur_hid = u.hidden;
        let cur_app = u.check_appends.unwrap_or(false);
        let cur_prio = u.priority;

        rows = rows.child(
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(p.line)
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .overflow_x_hidden()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.ink)
                                .child(u.name.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(p.hover)
                                .text_xs()
                                .text_color(p.ink_3)
                                .child(if src == UserSource::Guba { "股吧" } else { "同花顺" }),
                        )
                        .when_some(u.group.clone(), |el, g| {
                            el.child(div().text_xs().text_color(p.ink_3).child(g))
                        }),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("u-prio-{}-{}", src.as_str(), uid)))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if cur_prio == WatchPriority::High {
                                    p.stock_red_soft
                                } else {
                                    p.hover
                                })
                                .text_color(if cur_prio == WatchPriority::High {
                                    p.stock_red
                                } else {
                                    p.ink_2
                                })
                                .on_click(move |_, w, cx| {
                                    on_prio(
                                        SettingsAction::CycleUserPriority(
                                            src,
                                            uid_p.clone(),
                                            next_priority(cur_prio),
                                        ),
                                        w,
                                        cx,
                                    );
                                })
                                .child(format!("优先级:{}", priority_label(cur_prio))),
                        )
                        .when(src == UserSource::Guba, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("u-app-{uid}")))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if cur_app { p.accent_soft } else { p.hover })
                                    .text_color(if cur_app { p.accent } else { p.ink_3 })
                                    .on_click(move |_, w, cx| {
                                        on_app(
                                            SettingsAction::ToggleUserAppends(
                                                src,
                                                uid_a.clone(),
                                                !cur_app,
                                            ),
                                            w,
                                            cx,
                                        );
                                    })
                                    .child("追更"),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("u-mute-{}-{}", src.as_str(), uid)))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if cur_mute { p.warn_soft } else { p.hover })
                                .text_color(if cur_mute { p.warn } else { p.ink_3 })
                                .on_click(move |_, w, cx| {
                                    on_mute(
                                        SettingsAction::ToggleUserMute(
                                            src,
                                            uid_m.clone(),
                                            !cur_mute,
                                        ),
                                        w,
                                        cx,
                                    );
                                })
                                .child("静音"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("u-hid-{}-{}", src.as_str(), uid)))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if cur_hid { p.warn_soft } else { p.hover })
                                .text_color(if cur_hid { p.warn } else { p.ink_3 })
                                .on_click(move |_, w, cx| {
                                    on_hid(
                                        SettingsAction::ToggleUserHidden(
                                            src,
                                            uid_h.clone(),
                                            !cur_hid,
                                        ),
                                        w,
                                        cx,
                                    );
                                })
                                .child("隐藏"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("u-del-{}-{}", src.as_str(), uid)))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .text_color(p.danger)
                                .hover(|s| s.bg(p.hover))
                                .on_click(move |_, w, cx| {
                                    on_del(SettingsAction::DeleteUser(src, uid_d.clone()), w, cx);
                                })
                                .child("删除"),
                        ),
                ),
        );
    }

    rows.into_any_element()
}

fn render_general_tab(
    props: &SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;

    let toggle_row = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        h_flex()
            .w_full()
            .py_1p5()
            .items_center()
            .justify_between()
            .child(div().text_sm().text_color(p.ink).child(label))
            .child(
                div()
                    .id(id)
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .text_xs()
                    .cursor_pointer()
                    .bg(if on { p.accent } else { p.hover })
                    .text_color(if on { rgb(0xffffff).into() } else { p.ink_2 })
                    .on_click(move |_, w, cx| cb(w, cx))
                    .child(if on { "已开启" } else { "已关闭" }),
            )
    };

    let on_pm = on_action.clone();
    let on_pp = on_action.clone();
    let on_posts = on_action.clone();
    let on_replies = on_action.clone();
    let on_notify = on_action.clone();
    let on_sound = on_action.clone();
    let on_top = on_action.clone();
    let on_tray = on_action.clone();
    let on_auto = on_action.clone();
    let on_toast = on_action.clone();
    let on_tts = on_action.clone();

    let mut sound_chips = h_flex().gap_1p5().flex_wrap();
    for def in SOUNDS {
        let selected = props.desktop.default_sound == def.id;
        let sid_sel = def.id.to_string();
        let sid_pre = def.id.to_string();
        let on_sel = on_action.clone();
        let on_pre = on_action.clone();
        sound_chips = sound_chips.child(
            div()
                .id(SharedString::from(format!("snd-{}", def.id)))
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .bg(if selected { p.accent_soft } else { p.hover })
                .text_color(if selected { p.accent } else { p.ink_2 })
                .on_click(move |_, w, cx| {
                    on_sel(SettingsAction::SelectDefaultSound(sid_sel.clone()), w, cx);
                    on_pre(SettingsAction::PreviewSound(sid_pre.clone()), w, cx);
                })
                .child(def.label),
        );
    }

    v_flex()
        .w_full()
        .gap_4()
        .child(
            v_flex()
                .w_full()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(p.bg)
                .border_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink_3)
                        .child("轮询监控"),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().text_color(p.ink).child("轮询间隔"))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("poll-dec")
                                        .secondary()
                                        .small()
                                        .label("−10s")
                                        .on_click(move |_, w, cx| {
                                            on_pm(SettingsAction::AdjustPollInterval(-10), w, cx);
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_sm()
                                        .text_color(p.ink)
                                        .child(format!("{} 秒", props.config.poll_interval_seconds)),
                                )
                                .child(
                                    Button::new("poll-inc")
                                        .secondary()
                                        .small()
                                        .label("+10s")
                                        .on_click(move |_, w, cx| {
                                            on_pp(SettingsAction::AdjustPollInterval(10), w, cx);
                                        }),
                                ),
                        ),
                )
                .child(toggle_row(
                    "tog-posts",
                    "监控发帖与转发",
                    props.config.monitor_posts,
                    Box::new(move |w, cx| on_posts(SettingsAction::ToggleMonitorPosts, w, cx)),
                ))
                .child(toggle_row(
                    "tog-replies",
                    "监控评论回复",
                    props.config.monitor_replies,
                    Box::new(move |w, cx| on_replies(SettingsAction::ToggleMonitorReplies, w, cx)),
                )),
        )
        .child(
            v_flex()
                .w_full()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(p.bg)
                .border_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink_3)
                        .child("通知与提示音"),
                )
                .child(toggle_row(
                    "tog-notify",
                    "Windows 系统通知",
                    props.desktop.notify_enabled,
                    Box::new(move |w, cx| on_notify(SettingsAction::ToggleNotify, w, cx)),
                ))
                .child(toggle_row(
                    "tog-sound",
                    "新动态提示音",
                    props.desktop.sound_enabled,
                    Box::new(move |w, cx| on_sound(SettingsAction::ToggleSound, w, cx)),
                ))
                .child(sound_chips)
                .child(
                    h_flex()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("btn-test-toast")
                                .secondary()
                                .small()
                                .label("测试系统通知")
                                .on_click(move |_, w, cx| on_toast(SettingsAction::TestToast, w, cx)),
                        )
                        .child(
                            Button::new("btn-test-tts")
                                .secondary()
                                .small()
                                .label("测试语音播报")
                                .on_click(move |_, w, cx| on_tts(SettingsAction::TestTts, w, cx)),
                        ),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(p.bg)
                .border_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink_3)
                        .child("桌面窗口"),
                )
                .child(toggle_row(
                    "tog-top",
                    "窗口置顶",
                    props.desktop.always_on_top,
                    Box::new(move |w, cx| on_top(SettingsAction::ToggleAlwaysOnTop, w, cx)),
                ))
                .child(toggle_row(
                    "tog-tray",
                    "点击关闭最小化到系统托盘",
                    props.desktop.close_to_tray,
                    Box::new(move |w, cx| on_tray(SettingsAction::ToggleCloseToTray, w, cx)),
                ))
                .child(toggle_row(
                    "tog-auto",
                    "开机自动启动",
                    props.desktop.autostart,
                    Box::new(move |w, cx| on_auto(SettingsAction::ToggleAutostart, w, cx)),
                )),
        )
        .into_any_element()
}
