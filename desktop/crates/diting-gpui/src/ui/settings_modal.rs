//! 完整设置弹窗（5 个标签页，1:1 对齐旧版全部配置能力）：
//! 1. 监控用户：股吧/同花顺探测添加、颜色、分组、关注等级、专属提示音、语音开关、专属音色、追更、静音、隐藏、删除
//! 2. 分组管理：新建、删除、16 色传统色板配色、上移/下移排序
//! 3. 监控与桌面：股吧/同花顺/追加间隔、追加窗口、HTTP 代理、通知/音量/高-中-低分级提示音、置顶/托盘/启动最小化/自启
//! 4. 语音播报：系统语音/豆包 3.0、API Key 与默认音色标签、内置 4 种预设 + 自定义音色库增删/试听、语速/音量
//! 5. AI 日报：多 Profile 切换/增删、Thinking、测试连接、自定义日报提示词与恢复默认

use std::collections::HashMap;
use std::path::PathBuf;

use diting_core::engine::sound::SOUNDS;
use diting_core::engine::summary::{AiSettingsResp, THINKING_MODES};
use diting_core::models::{
    AppConfig, DesktopSettings, GroupConfig, TtsVoiceOption, UserConfig, UserSource, WatchPriority,
    PALETTE,
};
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{parse_hex_color, DitingPalette};
use crate::utils::content::user_initial;

/// 旧版内置 4 种常用豆包 3.0 音色预设。
pub const PRESET_DOUBAO_VOICES: &[(&str, &str)] = &[
    ("multi_female_tuanzi_v3_uranus_bigtts", "团子"),
    ("multi_female_xiaohe_taiwan_v3_uranus_bigtts", "小何（台湾）"),
    ("multi_male_taocheng_v3_uranus_bigtts", "陶成"),
    ("zh_female_cancan_mars_bigtts", "灿灿"),
];

/// 合并内置 4 种预设与用户自定义豆包音色列表（去重）。
pub fn merged_doubao_voices(custom: &[TtsVoiceOption]) -> Vec<TtsVoiceOption> {
    let mut out: Vec<TtsVoiceOption> = PRESET_DOUBAO_VOICES
        .iter()
        .map(|&(id, label)| TtsVoiceOption {
            id: id.to_string(),
            label: label.to_string(),
        })
        .collect();
    for c in custom {
        if !c.id.trim().is_empty() && !out.iter().any(|v| v.id == c.id) {
            out.push(c.clone());
        }
    }
    out
}

pub fn voice_label_for(id: &str, all_voices: &[TtsVoiceOption]) -> String {
    all_voices
        .iter()
        .find(|v| v.id == id)
        .map(|v| v.label.clone())
        .unwrap_or_else(|| {
            let chars: String = id.chars().take(8).collect();
            if id.chars().count() > 8 {
                format!("{chars}…")
            } else {
                chars
            }
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Users,
    Groups,
    General,
    Tts,
    Ai,
}

pub enum SettingsAction {
    Close,
    SwitchTab(SettingsTab),
    // 用户管理
    SetAddSource(UserSource),
    ProbeNewUser,
    AddUser,
    RefreshAvatars,
    CycleUserColor(UserSource, String),
    CycleUserGroup(UserSource, String),
    CycleUserSound(UserSource, String),
    ToggleUserTts(UserSource, String, bool),
    CycleUserTtsVoice(UserSource, String),
    ToggleUserMute(UserSource, String, bool),
    ToggleUserHidden(UserSource, String, bool),
    ToggleUserAppends(UserSource, String, bool),
    CycleUserPriority(UserSource, String, WatchPriority),
    DeleteUser(UserSource, String),
    // 分组管理
    AddGroup,
    DeleteGroup(usize),
    MoveGroup(usize, i32),
    CycleGroupColor(usize),
    // 监控与桌面
    AdjustPollInterval(i64),
    AdjustThsInterval(i64),
    AdjustAppendInterval(i64),
    AdjustAppendWindow(i64),
    SaveProxy,
    ToggleMonitorPosts,
    ToggleMonitorReplies,
    ToggleNotify,
    ToggleSound,
    AdjustSoundVolume(i16),
    SelectDefaultSound(String),
    CyclePrioritySound(WatchPriority),
    PreviewSound(String),
    ToggleAlwaysOnTop,
    ToggleCloseToTray,
    ToggleStartMinimized,
    ToggleAutostart,
    AdjustUiFontSize(i16),
    AdjustBodyFontSize(i16),
    AdjustUiZoom(i16),
    ResetTypography,
    TestToast,
    TestTts(Option<String>),
    // AI 日报
    SelectAiProfile(String),
    DeleteAiProfile(String),
    CycleAiThinking,
    SaveAiProfile,
    SaveAiPrompt,
    ResetAiPrompt,
    TestAiConnection,
    // TTS 音色库与凭据
    SetTtsProvider(String),
    AdjustTtsRate(f64),
    AdjustTtsVolume(i16),
    SelectDefaultDoubaoVoice(String),
    AddCustomDoubaoVoice,
    RemoveCustomDoubaoVoice(String),
    SaveTtsSettings,
}

pub struct SettingsProps<'a> {
    pub tab: SettingsTab,
    pub users: &'a [UserConfig],
    pub groups: &'a [GroupConfig],
    pub config: &'a AppConfig,
    pub desktop: &'a DesktopSettings,
    pub ui_zoom: u16,
    pub ui_font_size: u16,
    pub body_font_size: u16,
    pub add_uid_input: &'a Entity<InputState>,
    pub add_name_input: &'a Entity<InputState>,
    pub add_source: UserSource,
    pub probe_busy: bool,
    pub avatars: &'a HashMap<String, PathBuf>,
    pub avatar_refresh_busy: bool,
    pub new_group_input: &'a Entity<InputState>,
    pub proxy_input: &'a Entity<InputState>,
    pub ai_settings: Option<&'a AiSettingsResp>,
    pub ai_name_input: &'a Entity<InputState>,
    pub ai_url_input: &'a Entity<InputState>,
    pub ai_model_input: &'a Entity<InputState>,
    pub ai_key_input: &'a Entity<InputState>,
    pub ai_prompt_input: &'a Entity<InputState>,
    pub ai_thinking: &'a str,
    pub ai_busy: bool,
    pub tts_key_input: &'a Entity<InputState>,
    pub tts_voice_input: &'a Entity<InputState>,
    pub new_voice_label_input: &'a Entity<InputState>,
    pub new_voice_id_input: &'a Entity<InputState>,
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

fn sound_label(id: &str) -> &'static str {
    SOUNDS
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.label)
        .unwrap_or("清脆")
}

pub fn render_settings_modal(
    props: SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_bg = on_action.clone();
    let on_close = on_action.clone();

    let make_tab = |id: &'static str,
                    tab: SettingsTab,
                    label: String,
                    cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        let active = props.tab == tab;
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .text_xs()
            .cursor_pointer()
            .bg(if active {
                p.accent_soft
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if active { p.accent } else { p.ink_2 })
            .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
            .on_click(move |_, w, cx| cb(w, cx))
            .child(label)
    };

    let t_u = on_action.clone();
    let t_gr = on_action.clone();
    let t_ge = on_action.clone();
    let t_t = on_action.clone();
    let t_a = on_action.clone();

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
                .gap_1p5()
                .items_center()
                .child(
                    div()
                        .mr_1()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child("设置"),
                )
                .child(make_tab(
                    "set-tab-users",
                    SettingsTab::Users,
                    format!("监控用户 ({})", props.users.len()),
                    Box::new(move |w, cx| t_u(SettingsAction::SwitchTab(SettingsTab::Users), w, cx)),
                ))
                .child(make_tab(
                    "set-tab-groups",
                    SettingsTab::Groups,
                    format!("分组 ({})", props.groups.len()),
                    Box::new(move |w, cx| {
                        t_gr(SettingsAction::SwitchTab(SettingsTab::Groups), w, cx)
                    }),
                ))
                .child(make_tab(
                    "set-tab-general",
                    SettingsTab::General,
                    "监控与桌面".to_string(),
                    Box::new(move |w, cx| {
                        t_ge(SettingsAction::SwitchTab(SettingsTab::General), w, cx)
                    }),
                ))
                .child(make_tab(
                    "set-tab-tts",
                    SettingsTab::Tts,
                    "语音播报".to_string(),
                    Box::new(move |w, cx| t_t(SettingsAction::SwitchTab(SettingsTab::Tts), w, cx)),
                ))
                .child(make_tab(
                    "set-tab-ai",
                    SettingsTab::Ai,
                    "AI 日报".to_string(),
                    Box::new(move |w, cx| t_a(SettingsAction::SwitchTab(SettingsTab::Ai), w, cx)),
                )),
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
        SettingsTab::Groups => render_groups_tab(&props, on_action.clone()),
        SettingsTab::General => render_general_tab(&props, on_action.clone()),
        SettingsTab::Tts => render_tts_tab(&props, on_action.clone()),
        SettingsTab::Ai => render_ai_tab(&props, on_action.clone()),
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
                .w(px(780.0))
                .max_w(px(840.0))
                .h(px(600.0))
                .max_h(px(660.0))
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
                        .overflow_y_scrollbar()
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
    let all_voices = merged_doubao_voices(&props.desktop.doubao_custom_voices);
    let is_doubao = props.desktop.tts_provider == "doubao";

    let on_guba = on_action.clone();
    let on_ths = on_action.clone();
    let on_probe = on_action.clone();
    let on_add = on_action.clone();
    let on_refresh_avatars = on_action.clone();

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
                )
                .child(
                    Button::new("btn-refresh-avatars")
                        .secondary()
                        .small()
                        .label(if props.avatar_refresh_busy {
                            "刷新中…"
                        } else {
                            "刷新头像"
                        })
                        .on_click(move |_, w, cx| {
                            on_refresh_avatars(SettingsAction::RefreshAvatars, w, cx);
                        }),
                ),
        );

    let mut rows = v_flex().w_full().gap_2().child(add_bar);

    for u in props.users {
        let dot = u
            .color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(p.accent);
        let avatar_path = props.avatars.get(&u.source.skey(&u.uid)).cloned();
        let src = u.source;
        let uid = u.uid.clone();

        let on_col = on_action.clone();
        let on_grp = on_action.clone();
        let on_snd = on_action.clone();
        let on_tts = on_action.clone();
        let on_voice = on_action.clone();
        let on_mute = on_action.clone();
        let on_hid = on_action.clone();
        let on_app = on_action.clone();
        let on_prio = on_action.clone();
        let on_del = on_action.clone();

        let uid_c = uid.clone();
        let uid_g = uid.clone();
        let uid_s = uid.clone();
        let uid_t = uid.clone();
        let uid_v = uid.clone();
        let uid_m = uid.clone();
        let uid_h = uid.clone();
        let uid_a = uid.clone();
        let uid_p = uid.clone();
        let uid_d = uid.clone();

        let cur_mute = u.mute;
        let cur_hid = u.hidden;
        let cur_tts = u.tts;
        let cur_app = u.check_appends.unwrap_or(false);
        let cur_prio = u.priority;

        let group_label = u
            .group
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("未分组")
            .to_string();
        let sound_chip = match u.sound.as_deref() {
            Some(sid) => format!("音:{}", sound_label(sid)),
            None => "音:默认".to_string(),
        };
        let voice_chip = match u.tts_voice.as_deref() {
            Some(vid) => format!("声:{}", voice_label_for(vid, &all_voices)),
            None => "声:默认".to_string(),
        };

        rows = rows.child(
            v_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(p.line)
                .child(
                    // 第一行：色点（点切换16色）+ 名称 + 来源 + 分组（点切换分组）+ 删除
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "u-col-{}-{}",
                                            src.as_str(),
                                            uid
                                        )))
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .rounded_full()
                                        .bg(dot)
                                        .border_1()
                                        .border_color(p.line_strong)
                                        .cursor_pointer()
                                        .on_click(move |_, w, cx| {
                                            on_col(
                                                SettingsAction::CycleUserColor(src, uid_c.clone()),
                                                w,
                                                cx,
                                            );
                                        }),
                                )
                                .child(if let Some(path) = avatar_path {
                                    div()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .rounded(px(6.0))
                                        .overflow_hidden()
                                        .flex_shrink_0()
                                        .border_1()
                                        .border_color(p.line)
                                        .child(
                                            img(path)
                                                .size_full()
                                                .rounded(px(5.0))
                                                .object_fit(ObjectFit::Cover),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .rounded(px(6.0))
                                        .flex_shrink_0()
                                        .bg(dot.opacity(0.15))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(dot)
                                        .child(user_initial(&u.name))
                                        .into_any_element()
                                })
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
                                        .child(if src == UserSource::Guba {
                                            "股吧"
                                        } else {
                                            "同花顺"
                                        }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "u-grp-{}-{}",
                                            src.as_str(),
                                            uid
                                        )))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(p.bg)
                                        .border_1()
                                        .border_color(p.line)
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(p.hover))
                                        .on_click(move |_, w, cx| {
                                            on_grp(
                                                SettingsAction::CycleUserGroup(src, uid_g.clone()),
                                                w,
                                                cx,
                                            );
                                        })
                                        .child(format!("组:{group_label}")),
                                ),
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
                )
                .child(
                    // 第二行：优先级 + 专属提示音 + 语音开关 + 专属音色（豆包）+ 追更 + 静音 + 隐藏
                    h_flex()
                        .w_full()
                        .gap_1p5()
                        .flex_wrap()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "u-prio-{}-{}",
                                    src.as_str(),
                                    uid
                                )))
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
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "u-snd-{}-{}",
                                    src.as_str(),
                                    uid
                                )))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if u.sound.is_some() {
                                    p.accent_soft
                                } else {
                                    p.hover
                                })
                                .text_color(if u.sound.is_some() { p.accent } else { p.ink_2 })
                                .on_click(move |_, w, cx| {
                                    on_snd(
                                        SettingsAction::CycleUserSound(src, uid_s.clone()),
                                        w,
                                        cx,
                                    );
                                })
                                .child(sound_chip),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "u-tts-{}-{}",
                                    src.as_str(),
                                    uid
                                )))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if cur_tts { p.accent_soft } else { p.hover })
                                .text_color(if cur_tts { p.accent } else { p.ink_3 })
                                .on_click(move |_, w, cx| {
                                    on_tts(
                                        SettingsAction::ToggleUserTts(src, uid_t.clone(), !cur_tts),
                                        w,
                                        cx,
                                    );
                                })
                                .child(if cur_tts { "语音:开" } else { "语音:关" }),
                        )
                        .when(cur_tts && is_doubao, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "u-voice-{}-{}",
                                        src.as_str(),
                                        uid
                                    )))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if u.tts_voice.is_some() {
                                        p.accent_soft
                                    } else {
                                        p.hover
                                    })
                                    .text_color(if u.tts_voice.is_some() {
                                        p.accent
                                    } else {
                                        p.ink_2
                                    })
                                    .on_click(move |_, w, cx| {
                                        on_voice(
                                            SettingsAction::CycleUserTtsVoice(src, uid_v.clone()),
                                            w,
                                            cx,
                                        );
                                    })
                                    .child(voice_chip),
                            )
                        })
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
                                .id(SharedString::from(format!(
                                    "u-mute-{}-{}",
                                    src.as_str(),
                                    uid
                                )))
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
                                .id(SharedString::from(format!(
                                    "u-hid-{}-{}",
                                    src.as_str(),
                                    uid
                                )))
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
                        ),
                ),
        );
    }

    rows.into_any_element()
}

fn render_groups_tab(
    props: &SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_add = on_action.clone();

    let mut col = v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(p.bg)
                .border_1()
                .border_color(p.line)
                .child(div().flex_1().child(Input::new(props.new_group_input).small()))
                .child(
                    Button::new("grp-add-btn")
                        .primary()
                        .small()
                        .label("新建分组")
                        .on_click(move |_, w, cx| on_add(SettingsAction::AddGroup, w, cx)),
                ),
        );

    let total = props.groups.len();
    for (idx, g) in props.groups.iter().enumerate() {
        let dot = g
            .color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(p.ink_3);
        let color_name = g
            .color
            .as_deref()
            .and_then(|hex| {
                PALETTE
                    .iter()
                    .find(|(_, c)| c.eq_ignore_ascii_case(hex))
                    .map(|(n, _)| *n)
            })
            .unwrap_or("默认色");
        let member_count = props
            .users
            .iter()
            .filter(|u| u.group.as_deref() == Some(g.name.as_str()))
            .count();

        let on_col = on_action.clone();
        let on_up = on_action.clone();
        let on_dn = on_action.clone();
        let on_del = on_action.clone();

        col = col.child(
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
                        .child(
                            div()
                                .id(SharedString::from(format!("g-col-{idx}")))
                                .w(px(14.0))
                                .h(px(14.0))
                                .rounded_full()
                                .bg(dot)
                                .border_1()
                                .border_color(p.line_strong)
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_col(SettingsAction::CycleGroupColor(idx), w, cx);
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.ink)
                                .child(g.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.ink_3)
                                .child(format!("{member_count} 人 · {color_name}")),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .when(idx > 0, |r| {
                            r.child(
                                Button::new(SharedString::from(format!("g-up-{idx}")))
                                    .secondary()
                                    .small()
                                    .label("↑")
                                    .on_click(move |_, w, cx| {
                                        on_up(SettingsAction::MoveGroup(idx, -1), w, cx);
                                    }),
                            )
                        })
                        .when(idx + 1 < total, |r| {
                            r.child(
                                Button::new(SharedString::from(format!("g-dn-{idx}")))
                                    .secondary()
                                    .small()
                                    .label("↓")
                                    .on_click(move |_, w, cx| {
                                        on_dn(SettingsAction::MoveGroup(idx, 1), w, cx);
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("g-del-{idx}")))
                                .px_2()
                                .py_0p5()
                                .text_xs()
                                .text_color(p.danger)
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_del(SettingsAction::DeleteGroup(idx), w, cx);
                                })
                                .child("删除"),
                        ),
                ),
        );
    }

    col.into_any_element()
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
            .py_1()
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

    let stepper_row = |id_dec: &'static str,
                       id_inc: &'static str,
                       label: &'static str,
                       val_text: String,
                       dec_lbl: &'static str,
                       inc_lbl: &'static str,
                       on_dec: Box<dyn Fn(&mut Window, &mut App) + 'static>,
                       on_inc: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(div().text_sm().text_color(p.ink).child(label))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(id_dec)
                            .secondary()
                            .small()
                            .label(dec_lbl)
                            .on_click(move |_, w, cx| on_dec(w, cx)),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .text_center()
                            .font_family("JetBrains Mono")
                            .text_sm()
                            .text_color(p.ink)
                            .child(val_text),
                    )
                    .child(
                        Button::new(id_inc)
                            .secondary()
                            .small()
                            .label(inc_lbl)
                            .on_click(move |_, w, cx| on_inc(w, cx)),
                    ),
            )
    };

    let on_pm = on_action.clone();
    let on_pp = on_action.clone();
    let on_tm = on_action.clone();
    let on_tp = on_action.clone();
    let on_am = on_action.clone();
    let on_ap = on_action.clone();
    let on_wm = on_action.clone();
    let on_wp = on_action.clone();
    let on_proxy = on_action.clone();
    let on_posts = on_action.clone();
    let on_replies = on_action.clone();
    let on_notify = on_action.clone();
    let on_sound = on_action.clone();
    let on_svm = on_action.clone();
    let on_svp = on_action.clone();
    let on_ph = on_action.clone();
    let on_pn = on_action.clone();
    let on_pl = on_action.clone();
    let on_top = on_action.clone();
    let on_tray = on_action.clone();
    let on_smin = on_action.clone();
    let on_auto = on_action.clone();
    let on_uf_dec = on_action.clone();
    let on_uf_inc = on_action.clone();
    let on_bf_dec = on_action.clone();
    let on_bf_inc = on_action.clone();
    let on_zm_dec = on_action.clone();
    let on_zm_inc = on_action.clone();
    let on_rst_typo = on_action.clone();
    let on_toast = on_action.clone();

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
        .gap_3()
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
                        .child("轮询与代理"),
                )
                .child(stepper_row(
                    "poll-dec",
                    "poll-inc",
                    "股吧轮询间隔",
                    format!("{} 秒", props.config.poll_interval_seconds),
                    "−10s",
                    "+10s",
                    Box::new(move |w, cx| on_pm(SettingsAction::AdjustPollInterval(-10), w, cx)),
                    Box::new(move |w, cx| on_pp(SettingsAction::AdjustPollInterval(10), w, cx)),
                ))
                .child(stepper_row(
                    "ths-dec",
                    "ths-inc",
                    "同花顺轮询间隔",
                    format!("{} 秒", props.config.ths_poll_interval_seconds),
                    "−30s",
                    "+30s",
                    Box::new(move |w, cx| on_tm(SettingsAction::AdjustThsInterval(-30), w, cx)),
                    Box::new(move |w, cx| on_tp(SettingsAction::AdjustThsInterval(30), w, cx)),
                ))
                .child(stepper_row(
                    "app-dec",
                    "app-inc",
                    "帖子追加检查间隔",
                    format!("{} 秒", props.config.append_check_interval_seconds),
                    "−60s",
                    "+60s",
                    Box::new(move |w, cx| on_am(SettingsAction::AdjustAppendInterval(-60), w, cx)),
                    Box::new(move |w, cx| on_ap(SettingsAction::AdjustAppendInterval(60), w, cx)),
                ))
                .child(stepper_row(
                    "win-dec",
                    "win-inc",
                    "追更有效窗口",
                    format!("{} 小时", props.config.append_window_hours),
                    "−6h",
                    "+6h",
                    Box::new(move |w, cx| on_wm(SettingsAction::AdjustAppendWindow(-6), w, cx)),
                    Box::new(move |w, cx| on_wp(SettingsAction::AdjustAppendWindow(6), w, cx)),
                ))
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
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .pt_1()
                        .items_center()
                        .child(div().text_xs().text_color(p.ink_2).child("HTTP 代理"))
                        .child(div().flex_1().child(Input::new(props.proxy_input).small()))
                        .child(
                            Button::new("btn-save-proxy")
                                .secondary()
                                .small()
                                .label("保存代理")
                                .on_click(move |_, w, cx| {
                                    on_proxy(SettingsAction::SaveProxy, w, cx)
                                }),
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
                        .child("通知与分级提示音"),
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
                .child(stepper_row(
                    "svol-dec",
                    "svol-inc",
                    "提示音音量",
                    format!("{}%", props.desktop.sound_volume),
                    "−10",
                    "+10",
                    Box::new(move |w, cx| on_svm(SettingsAction::AdjustSoundVolume(-10), w, cx)),
                    Box::new(move |w, cx| on_svp(SettingsAction::AdjustSoundVolume(10), w, cx)),
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(p.ink_2).child("分级音色"))
                        .child(
                            Button::new("psnd-high")
                                .secondary()
                                .small()
                                .label(format!(
                                    "高:{}",
                                    sound_label(&props.desktop.priority_sounds.high)
                                ))
                                .on_click(move |_, w, cx| {
                                    on_ph(
                                        SettingsAction::CyclePrioritySound(WatchPriority::High),
                                        w,
                                        cx,
                                    )
                                }),
                        )
                        .child(
                            Button::new("psnd-normal")
                                .secondary()
                                .small()
                                .label(format!(
                                    "中:{}",
                                    sound_label(&props.desktop.priority_sounds.normal)
                                ))
                                .on_click(move |_, w, cx| {
                                    on_pn(
                                        SettingsAction::CyclePrioritySound(WatchPriority::Normal),
                                        w,
                                        cx,
                                    )
                                }),
                        )
                        .child(
                            Button::new("psnd-low")
                                .secondary()
                                .small()
                                .label(format!(
                                    "低:{}",
                                    sound_label(&props.desktop.priority_sounds.low)
                                ))
                                .on_click(move |_, w, cx| {
                                    on_pl(
                                        SettingsAction::CyclePrioritySound(WatchPriority::Low),
                                        w,
                                        cx,
                                    )
                                }),
                        ),
                )
                .child(sound_chips)
                .child(
                    h_flex().gap_2().pt_1().child(
                        Button::new("btn-test-toast")
                            .secondary()
                            .small()
                            .label("测试系统通知")
                            .on_click(move |_, w, cx| on_toast(SettingsAction::TestToast, w, cx)),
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
                    "tog-smin",
                    "启动时最小化到托盘",
                    props.desktop.start_minimized,
                    Box::new(move |w, cx| on_smin(SettingsAction::ToggleStartMinimized, w, cx)),
                ))
                .child(toggle_row(
                    "tog-auto",
                    "开机自动启动",
                    props.desktop.autostart,
                    Box::new(move |w, cx| on_auto(SettingsAction::ToggleAutostart, w, cx)),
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
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink_3)
                                .child("字体与显示"),
                        )
                        .child(
                            div()
                                .id("btn-reset-typo-set")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .text_color(p.accent)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .on_click(move |_, w, cx| {
                                    on_rst_typo(SettingsAction::ResetTypography, w, cx);
                                })
                                .child("恢复默认"),
                        ),
                )
                .child(stepper_row(
                    "uifont-dec",
                    "uifont-inc",
                    "UI 字体大小",
                    format!("{}px", props.ui_font_size),
                    "−",
                    "+",
                    Box::new(move |w, cx| on_uf_dec(SettingsAction::AdjustUiFontSize(-1), w, cx)),
                    Box::new(move |w, cx| on_uf_inc(SettingsAction::AdjustUiFontSize(1), w, cx)),
                ))
                .child(stepper_row(
                    "bodyfont-dec",
                    "bodyfont-inc",
                    "正文文字大小",
                    format!("{}px", props.body_font_size),
                    "−",
                    "+",
                    Box::new(move |w, cx| on_bf_dec(SettingsAction::AdjustBodyFontSize(-1), w, cx)),
                    Box::new(move |w, cx| on_bf_inc(SettingsAction::AdjustBodyFontSize(1), w, cx)),
                ))
                .child(stepper_row(
                    "zoom-dec",
                    "zoom-inc",
                    "界面整体缩放",
                    format!("{}%", props.ui_zoom),
                    "−5%",
                    "+5%",
                    Box::new(move |w, cx| on_zm_dec(SettingsAction::AdjustUiZoom(-5), w, cx)),
                    Box::new(move |w, cx| on_zm_inc(SettingsAction::AdjustUiZoom(5), w, cx)),
                )),
        )
        .into_any_element()
}

fn render_tts_tab(
    props: &SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let is_doubao = props.desktop.tts_provider == "doubao";
    let all_voices = merged_doubao_voices(&props.desktop.doubao_custom_voices);

    let on_sys = on_action.clone();
    let on_db = on_action.clone();
    let on_r_dec = on_action.clone();
    let on_r_inc = on_action.clone();
    let on_v_dec = on_action.clone();
    let on_v_inc = on_action.clone();
    let on_add_v = on_action.clone();
    let on_save = on_action.clone();
    let on_test = on_action.clone();

    let mut voice_rows = v_flex().w_full().gap_1p5();
    for v in &all_voices {
        let is_def = props.desktop.doubao_default_voice == v.id;
        let is_preset = PRESET_DOUBAO_VOICES.iter().any(|(pid, _)| *pid == v.id);
        let id_sel = v.id.clone();
        let id_test = v.id.clone();
        let id_del = v.id.clone();
        let on_sel = on_action.clone();
        let on_t = on_action.clone();
        let on_del = on_action.clone();

        voice_rows = voice_rows.child(
            h_flex()
                .w_full()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .border_1()
                .border_color(if is_def { p.accent } else { p.line })
                .bg(if is_def { p.accent_soft } else { p.card })
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .id(SharedString::from(format!("dbv-sel-{}", v.id)))
                        .flex_1()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .on_click(move |_, w, cx| {
                            on_sel(
                                SettingsAction::SelectDefaultDoubaoVoice(id_sel.clone()),
                                w,
                                cx,
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_def { p.accent } else { p.ink })
                                .child(v.label.clone()),
                        )
                        .child(
                            div()
                                .font_family("JetBrains Mono")
                                .text_xs()
                                .text_color(p.ink_3)
                                .child(v.id.clone()),
                        )
                        .when(is_def, |el| {
                            el.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(p.accent)
                                    .text_size(px(10.0))
                                    .text_color(rgb(0xffffff))
                                    .child("默认"),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("dbv-tst-{}", v.id)))
                                .text_xs()
                                .text_color(p.accent)
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_t(SettingsAction::TestTts(Some(id_test.clone())), w, cx)
                                })
                                .child("试听"),
                        )
                        .when(!is_preset, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("dbv-del-{}", v.id)))
                                    .text_xs()
                                    .text_color(p.danger)
                                    .cursor_pointer()
                                    .on_click(move |_, w, cx| {
                                        on_del(
                                            SettingsAction::RemoveCustomDoubaoVoice(id_del.clone()),
                                            w,
                                            cx,
                                        )
                                    })
                                    .child("删除"),
                            )
                        }),
                ),
        );
    }

    v_flex()
        .w_full()
        .gap_3()
        .child(
            v_flex()
                .w_full()
                .p_3()
                .gap_2p5()
                .rounded_lg()
                .bg(p.bg)
                .border_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink_3)
                        .child("语音引擎与全局参数"),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("tts-prov-sys")
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if !is_doubao { p.accent_soft } else { p.card })
                                .text_color(if !is_doubao { p.accent } else { p.ink_2 })
                                .on_click(move |_, w, cx| {
                                    on_sys(
                                        SettingsAction::SetTtsProvider("system".to_string()),
                                        w,
                                        cx,
                                    )
                                })
                                .child("Windows 系统语音"),
                        )
                        .child(
                            div()
                                .id("tts-prov-doubao")
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .text_xs()
                                .cursor_pointer()
                                .bg(if is_doubao { p.accent_soft } else { p.card })
                                .text_color(if is_doubao { p.accent } else { p.ink_2 })
                                .on_click(move |_, w, cx| {
                                    on_db(
                                        SettingsAction::SetTtsProvider("doubao".to_string()),
                                        w,
                                        cx,
                                    )
                                })
                                .child("豆包语音合成 3.0"),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().text_color(p.ink).child("播报语速"))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("tts-rate-dec")
                                        .secondary()
                                        .small()
                                        .label("−0.1")
                                        .on_click(move |_, w, cx| {
                                            on_r_dec(SettingsAction::AdjustTtsRate(-0.1), w, cx)
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_sm()
                                        .text_color(p.ink)
                                        .child(format!("{:.1}x", props.config.tts_rate)),
                                )
                                .child(
                                    Button::new("tts-rate-inc")
                                        .secondary()
                                        .small()
                                        .label("+0.1")
                                        .on_click(move |_, w, cx| {
                                            on_r_inc(SettingsAction::AdjustTtsRate(0.1), w, cx)
                                        }),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().text_color(p.ink).child("播报音量"))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("tts-vol-dec")
                                        .secondary()
                                        .small()
                                        .label("−10")
                                        .on_click(move |_, w, cx| {
                                            on_v_dec(SettingsAction::AdjustTtsVolume(-10), w, cx)
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_sm()
                                        .text_color(p.ink)
                                        .child(format!("{}%", props.config.tts_volume)),
                                )
                                .child(
                                    Button::new("tts-vol-inc")
                                        .secondary()
                                        .small()
                                        .label("+10")
                                        .on_click(move |_, w, cx| {
                                            on_v_inc(SettingsAction::AdjustTtsVolume(10), w, cx)
                                        }),
                                ),
                        ),
                ),
        )
        .when(is_doubao, |col| {
            col.child(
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
                            .child("豆包 3.0 接口凭据"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(76.0)).text_xs().text_color(p.ink_2).child("API Key"))
                            .child(div().flex_1().child(Input::new(props.tts_key_input).small())),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(76.0))
                                    .text_xs()
                                    .text_color(p.ink_2)
                                    .child("默认音色 ID"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(props.tts_voice_input).small()),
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
                            .child("豆包音色库（点击设为默认；可在「监控用户」页为不同博主单独指定音色）"),
                    )
                    .child(voice_rows)
                    .child(
                        h_flex()
                            .gap_2()
                            .pt_1()
                            .items_center()
                            .child(
                                div()
                                    .w(px(140.0))
                                    .child(Input::new(props.new_voice_label_input).small()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(props.new_voice_id_input).small()),
                            )
                            .child(
                                Button::new("dbv-add-btn")
                                    .secondary()
                                    .small()
                                    .label("添加音色")
                                    .on_click(move |_, w, cx| {
                                        on_add_v(SettingsAction::AddCustomDoubaoVoice, w, cx)
                                    }),
                            ),
                    ),
            )
        })
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("tts-tab-test")
                        .secondary()
                        .small()
                        .label("试听默认音色")
                        .on_click(move |_, w, cx| on_test(SettingsAction::TestTts(None), w, cx)),
                )
                .child(
                    Button::new("tts-tab-save")
                        .primary()
                        .small()
                        .label("保存凭据与音色")
                        .on_click(move |_, w, cx| on_save(SettingsAction::SaveTtsSettings, w, cx)),
                ),
        )
        .into_any_element()
}

fn render_ai_tab(
    props: &SettingsProps<'_>,
    on_action: impl Fn(SettingsAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_think = on_action.clone();
    let on_test = on_action.clone();
    let on_save = on_action.clone();
    let on_save_prompt = on_action.clone();
    let on_reset_prompt = on_action.clone();

    let mut col = v_flex().w_full().gap_3();

    if let Some(ai) = props.ai_settings {
        if !ai.profiles.is_empty() {
            let mut list_box = v_flex()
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
                        .child("已配置接口（点击切换当前生效模型）"),
                );

            for prof in &ai.profiles {
                let is_active = ai.active == prof.id;
                let id_sel = prof.id.clone();
                let id_del = prof.id.clone();
                let on_sel = on_action.clone();
                let on_del = on_action.clone();

                list_box = list_box.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(if is_active { p.accent } else { p.line })
                        .bg(if is_active { p.accent_soft } else { p.card })
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .id(SharedString::from(format!("ai-prof-{}", prof.id)))
                                .flex_1()
                                .gap_2()
                                .items_center()
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_sel(SettingsAction::SelectAiProfile(id_sel.clone()), w, cx)
                                })
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_active { p.accent } else { p.ink })
                                        .child(prof.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_xs()
                                        .text_color(p.ink_2)
                                        .child(prof.model.clone()),
                                )
                                .when(prof.has_key, |el| {
                                    el.child(
                                        div()
                                            .font_family("JetBrains Mono")
                                            .text_xs()
                                            .text_color(p.ink_3)
                                            .child(prof.key_hint.clone()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ai-del-{}", prof.id)))
                                .text_xs()
                                .text_color(p.danger)
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_del(SettingsAction::DeleteAiProfile(id_del.clone()), w, cx)
                                })
                                .child("删除"),
                        ),
                );
            }
            col = col.child(list_box);
        }
    }

    let think_label = if props.ai_thinking.is_empty() {
        "默认".to_string()
    } else {
        props.ai_thinking.to_string()
    };

    let form = v_flex()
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
                .child("新增或更新接口配置"),
        )
        .child(
            h_flex()
                .gap_2()
                .child(div().flex_1().child(Input::new(props.ai_name_input).small()))
                .child(div().flex_1().child(Input::new(props.ai_model_input).small())),
        )
        .child(Input::new(props.ai_url_input).small())
        .child(Input::new(props.ai_key_input).small())
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pt_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(p.ink_2).child("思考模式"))
                        .child(
                            div()
                                .id("ai-cycle-thinking")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(p.card)
                                .border_1()
                                .border_color(p.line)
                                .text_xs()
                                .text_color(p.ink)
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    on_think(SettingsAction::CycleAiThinking, w, cx)
                                })
                                .child(format!(
                                    "{think_label} ({}/{})",
                                    THINKING_MODES
                                        .iter()
                                        .position(|m| *m == props.ai_thinking)
                                        .unwrap_or(0)
                                        + 1,
                                    THINKING_MODES.len()
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("ai-btn-test")
                                .secondary()
                                .small()
                                .label(if props.ai_busy { "测试中…" } else { "测试连接" })
                                .on_click(move |_, w, cx| {
                                    on_test(SettingsAction::TestAiConnection, w, cx)
                                }),
                        )
                        .child(
                            Button::new("ai-btn-save")
                                .primary()
                                .small()
                                .label("保存并设为当前")
                                .on_click(move |_, w, cx| {
                                    on_save(SettingsAction::SaveAiProfile, w, cx)
                                }),
                        ),
                ),
        );

    let prompt_box = v_flex()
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
                .child("日报自定义提示词（留空则使用默认结构）"),
        )
        .child(Input::new(props.ai_prompt_input).small())
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("ai-prompt-reset")
                        .secondary()
                        .small()
                        .label("恢复默认")
                        .on_click(move |_, w, cx| {
                            on_reset_prompt(SettingsAction::ResetAiPrompt, w, cx)
                        }),
                )
                .child(
                    Button::new("ai-prompt-save")
                        .primary()
                        .small()
                        .label("保存提示词")
                        .on_click(move |_, w, cx| {
                            on_save_prompt(SettingsAction::SaveAiPrompt, w, cx)
                        }),
                ),
        );

    col.child(form).child(prompt_box).into_any_element()
}
