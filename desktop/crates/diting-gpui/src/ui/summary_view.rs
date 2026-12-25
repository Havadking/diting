//! AI 日报视图（按博主与日期查看缓存/生成 Markdown 日报，支持划词复制）。

use std::collections::HashSet;

use diting_core::db::summaries::SummaryRecord;
use diting_core::models::UserConfig;
use gpui_kit::component::button::*;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{parse_hex_color, DitingPalette};
use crate::utils::content::weekday_of;

pub enum SummaryAction {
    PrevDay,
    NextDay,
    Today,
    SelectUser(String),
    Generate { force: bool },
    CopyMarkdown(String),
    OpenAiSettings,
}

pub struct SummaryViewProps<'a> {
    pub date: &'a str,
    pub selected_user: Option<&'a str>,
    pub users: &'a [UserConfig],
    pub done_users: &'a HashSet<String>,
    pub current_count: usize,
    pub summary: Option<&'a SummaryRecord>,
    pub busy: bool,
    pub error: Option<&'a str>,
    pub zoom_pct: u16,
    pub palette: &'a DitingPalette,
}

pub fn render_summary_view(
    props: SummaryViewProps<'_>,
    on_action: impl Fn(SummaryAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let scale = props.zoom_pct.clamp(75, 150) as f32 / 100.0;
    let body_px = px(14.0 * scale);
    let sub_px = px(12.0 * scale);

    let on_prev = on_action.clone();
    let on_next = on_action.clone();
    let on_today = on_action.clone();
    let on_gen = on_action.clone();
    let on_regen = on_action.clone();
    let on_copy = on_action.clone();
    let on_ai_cfg = on_action.clone();

    let wd = weekday_of(props.date);

    // 顶部日期与操作控制栏
    let toolbar = h_flex()
        .w_full()
        .px_4()
        .py_2p5()
        .gap_3()
        .items_center()
        .justify_between()
        .bg(p.card)
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new("sum-prev-day")
                        .secondary()
                        .small()
                        .label("‹ 前一天")
                        .on_click(move |_, w, cx| on_prev(SummaryAction::PrevDay, w, cx)),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(p.bg)
                        .font_family("JetBrains Mono")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(format!("{} {wd}", props.date)),
                )
                .child(
                    Button::new("sum-next-day")
                        .secondary()
                        .small()
                        .label("后一天 ›")
                        .on_click(move |_, w, cx| on_next(SummaryAction::NextDay, w, cx)),
                )
                .child(
                    Button::new("sum-today")
                        .ghost()
                        .small()
                        .label("今天")
                        .on_click(move |_, w, cx| on_today(SummaryAction::Today, w, cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.ink_3)
                        .child(format!("当日有效动态 {} 条", props.current_count)),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .when_some(props.summary, |row, rec| {
                    let text = rec.text.clone();
                    row.child(
                        Button::new("sum-copy")
                            .secondary()
                            .small()
                            .label("复制 Markdown")
                            .on_click(move |_, w, cx| {
                                on_copy(SummaryAction::CopyMarkdown(text.clone()), w, cx)
                            }),
                    )
                    .child(
                        Button::new("sum-regen")
                            .secondary()
                            .small()
                            .label(if props.busy { "生成中…" } else { "重新生成" })
                            .on_click(move |_, w, cx| {
                                on_regen(SummaryAction::Generate { force: true }, w, cx)
                            }),
                    )
                })
                .when(props.summary.is_none(), |row| {
                    row.child(
                        Button::new("sum-gen")
                            .primary()
                            .small()
                            .label(if props.busy { "生成中…" } else { "生成日报" })
                            .on_click(move |_, w, cx| {
                                on_gen(SummaryAction::Generate { force: false }, w, cx)
                            }),
                    )
                })
                .child(
                    Button::new("sum-ai-cfg")
                        .ghost()
                        .small()
                        .label("AI 设置")
                        .on_click(move |_, w, cx| on_ai_cfg(SummaryAction::OpenAiSettings, w, cx)),
                ),
        );

    // 博主选择胶囊条
    let mut user_strip = h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_1p5()
        .flex_wrap()
        .bg(p.bg)
        .border_b_1()
        .border_color(p.line);

    for u in props.users {
        let active = props.selected_user == Some(u.name.as_str());
        let done = props.done_users.contains(&u.name);
        let dot = u
            .color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(p.accent);
        let uname = u.name.clone();
        let on_sel = on_action.clone();

        user_strip = user_strip.child(
            h_flex()
                .id(SharedString::from(format!("sum-u-{}", u.name)))
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .border_1()
                .border_color(if active { p.accent } else { p.line })
                .bg(if active { p.accent_soft } else { p.card })
                .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
                .on_click(move |_, w, cx| on_sel(SummaryAction::SelectUser(uname.clone()), w, cx))
                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot))
                .child(
                    div()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { p.accent } else { p.ink })
                        .child(u.name.clone()),
                )
                .when(done, |el| {
                    el.child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(p.ok))
                }),
        );
    }

    // 主体内容区
    let content: AnyElement = if props.busy {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(p.ink_2)
            .child("正在调用 AI 生成日报…")
            .into_any_element()
    } else if let Some(err) = props.error {
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .child(div().text_sm().text_color(p.danger).child(err.to_string()))
            .into_any_element()
    } else if let Some(rec) = props.summary {
        let meta = format!(
            "{} · {} · {} · 基于 {} 条动态 · 生成于 {}",
            rec.name, rec.date, rec.model, rec.item_count, rec.created_at
        );
        div()
            .id("summary-md-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scrollbar()
            .p_5()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(920.0))
                    .mx_auto()
                    .p_5()
                    .gap_3()
                    .rounded_xl()
                    .bg(p.card)
                    .border_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .pb_2()
                            .border_b_1()
                            .border_color(p.line)
                            .font_family("JetBrains Mono")
                            .text_size(sub_px)
                            .text_color(p.ink_3)
                            .child(meta),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(body_px)
                            .text_color(p.ink)
                            .child(
                                TextView::markdown(
                                    SharedString::from(format!("sum-md-{}-{}", rec.name, rec.date)),
                                    rec.text.clone(),
                                )
                                .selectable(true),
                            ),
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(p.ink_3)
            .child(if props.selected_user.is_none() {
                "请选择一位博主"
            } else if props.current_count == 0 {
                "该博主当日暂无有效动态"
            } else {
                "尚未生成日报，点击右上角「生成日报」"
            })
            .into_any_element()
    };

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(p.bg)
        .child(toolbar)
        .child(user_strip)
        .child(content)
        .into_any_element()
}
