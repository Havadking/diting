//! 「我的评论」视图（历史评论同步、进度展示、关键词与回复对象筛选、分页浏览）。

use diting_core::db::my_replies::{MyReplyEntry, MyReplyTarget, MySyncMeta, MySyncState};
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;

pub enum MineAction {
    Sync { full: bool },
    CancelSync,
    SelectTarget(Option<String>),
    LoadMore,
    CopyText(String),
    OpenLink(String),
}

pub struct MineViewProps<'a> {
    pub uid_input: &'a Entity<InputState>,
    pub search_input: &'a Entity<InputState>,
    pub items: &'a [MyReplyEntry],
    pub total: u64,
    pub matched: u64,
    pub has_more: bool,
    pub loading_more: bool,
    pub targets: &'a [MyReplyTarget],
    pub selected_target: Option<&'a str>,
    pub meta: Option<&'a MySyncMeta>,
    pub sync_state: &'a MySyncState,
    pub zoom_pct: u16,
    pub palette: &'a DitingPalette,
}

pub fn render_mine_view(
    props: MineViewProps<'_>,
    on_action: impl Fn(MineAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let scale = props.zoom_pct.clamp(75, 150) as f32 / 100.0;
    let body_px = px(14.0 * scale);
    let sub_px = px(12.0 * scale);

    let on_sync = on_action.clone();
    let on_full = on_action.clone();
    let on_cancel = on_action.clone();
    let on_all_t = on_action.clone();
    let on_more = on_action.clone();

    let sync_running = props.sync_state.running;

    // 顶部控制条：UID、同步/全量/取消、搜索框
    let toolbar = h_flex()
        .w_full()
        .px_4()
        .py_2p5()
        .gap_2()
        .items_center()
        .justify_between()
        .bg(p.card)
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().w(px(190.0)).child(Input::new(props.uid_input).small()))
                .when(!sync_running, |row| {
                    row.child(
                        Button::new("mine-sync")
                            .primary()
                            .small()
                            .label("同步最新")
                            .on_click(move |_, w, cx| {
                                on_sync(MineAction::Sync { full: false }, w, cx)
                            }),
                    )
                    .child(
                        Button::new("mine-sync-full")
                            .secondary()
                            .small()
                            .label("全量同步")
                            .on_click(move |_, w, cx| {
                                on_full(MineAction::Sync { full: true }, w, cx)
                            }),
                    )
                })
                .when(sync_running, |row| {
                    row.child(
                        Button::new("mine-cancel")
                            .secondary()
                            .small()
                            .label("停止同步")
                            .on_click(move |_, w, cx| on_cancel(MineAction::CancelSync, w, cx)),
                    )
                })
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_xs()
                        .text_color(p.ink_3)
                        .child(format!("共 {} 条 / 命中 {} 条", props.total, props.matched)),
                ),
        )
        .child(div().w(px(240.0)).child(Input::new(props.search_input).small()));

    // 同步状态条
    let status_text = if sync_running {
        Some(format!(
            "同步中：{}（第 {} 页，新增 {} 条）",
            props.sync_state.text, props.sync_state.page, props.sync_state.added
        ))
    } else if !props.sync_state.error.is_empty() {
        Some(format!("同步失败：{}", props.sync_state.error))
    } else if let Some(m) = props.meta {
        if !m.last_sync.is_empty() {
            Some(format!(
                "上次同步：{} · {}",
                m.last_sync,
                if m.complete { "历史已同步完整" } else { "仍有更早历史可续翻" }
            ))
        } else {
            None
        }
    } else {
        None
    };

    // 回复对象筛选条
    let mut target_strip = h_flex()
        .w_full()
        .px_4()
        .py_1p5()
        .gap_1p5()
        .flex_wrap()
        .bg(p.bg)
        .border_b_1()
        .border_color(p.line)
        .child(
            div()
                .id("mine-t-all")
                .px_2()
                .py_0p5()
                .rounded_full()
                .text_xs()
                .cursor_pointer()
                .bg(if props.selected_target.is_none() {
                    p.accent_soft
                } else {
                    p.card
                })
                .text_color(if props.selected_target.is_none() {
                    p.accent
                } else {
                    p.ink_2
                })
                .on_click(move |_, w, cx| on_all_t(MineAction::SelectTarget(None), w, cx))
                .child("全部回复对象"),
        );

    for t in props.targets.iter().take(18) {
        let active = props.selected_target == Some(t.user.as_str());
        let name = t.user.clone();
        let on_t = on_action.clone();
        target_strip = target_strip.child(
            div()
                .id(SharedString::from(format!("mine-t-{}", t.user)))
                .px_2()
                .py_0p5()
                .rounded_full()
                .text_xs()
                .cursor_pointer()
                .bg(if active { p.accent_soft } else { p.card })
                .text_color(if active { p.accent } else { p.ink_2 })
                .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
                .on_click(move |_, w, cx| {
                    on_t(MineAction::SelectTarget(Some(name.clone())), w, cx)
                })
                .child(format!("{} ({})", t.user, t.count)),
        );
    }

    // 评论列表
    let mut list_col = v_flex().w_full().max_w(px(960.0)).mx_auto().gap_2p5().p_4();
    if props.items.is_empty() {
        list_col = list_col.child(
            div()
                .py_12()
                .text_center()
                .text_sm()
                .text_color(p.ink_3)
                .child("暂无评论记录，填入你的股吧 UID 后点击「同步最新」"),
        );
    } else {
        for it in props.items {
            let copy_txt = it.content.clone();
            let link = it.link.clone();
            let on_c = on_action.clone();
            let on_l = on_action.clone();

            let mut card = v_flex()
                .w_full()
                .p_3()
                .gap_1p5()
                .rounded_lg()
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .when(!it.bar.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(p.hover)
                                            .text_size(sub_px)
                                            .text_color(p.ink_2)
                                            .child(it.bar.clone()),
                                    )
                                })
                                .when(!it.post_title.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(sub_px)
                                            .text_color(p.ink_2)
                                            .child(format!("《{}》", it.post_title)),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("mine-cp-{}", it.key)))
                                        .text_size(sub_px)
                                        .text_color(p.ink_3)
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(p.ink))
                                        .on_click(move |_, w, cx| {
                                            on_c(MineAction::CopyText(copy_txt.clone()), w, cx)
                                        })
                                        .child("复制"),
                                )
                                .when(!link.is_empty(), |el| {
                                    let l = link.clone();
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!("mine-lk-{}", it.key)))
                                            .text_size(sub_px)
                                            .text_color(p.ink_3)
                                            .cursor_pointer()
                                            .hover(|s| s.text_color(p.accent))
                                            .on_click(move |_, w, cx| {
                                                on_l(MineAction::OpenLink(l.clone()), w, cx)
                                            })
                                            .child("原文 ↗"),
                                    )
                                })
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_size(sub_px)
                                        .text_color(p.ink_3)
                                        .child(it.time.clone()),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(body_px)
                        .text_color(p.ink)
                        .child(
                            TextView::markdown(
                                SharedString::from(format!("mine-body-{}", it.key)),
                                it.content.clone(),
                            )
                            .selectable(true),
                        ),
                );

            if !it.to_text.is_empty() || !it.to_user.is_empty() {
                card = card.child(
                    v_flex()
                        .w_full()
                        .pl_2p5()
                        .py_1()
                        .border_l_2()
                        .border_color(p.line_strong)
                        .bg(p.hover)
                        .rounded_r_sm()
                        .when(!it.to_user.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(sub_px)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.ink_2)
                                    .child(format!("回复 @{}", it.to_user)),
                            )
                        })
                        .when(!it.to_text.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(sub_px)
                                    .text_color(p.ink_2)
                                    .child(it.to_text.clone()),
                            )
                        }),
                );
            }

            list_col = list_col.child(card);
        }

        if props.has_more {
            list_col = list_col.child(
                div().py_3().flex().justify_center().child(
                    Button::new("mine-load-more")
                        .secondary()
                        .small()
                        .label(if props.loading_more { "加载中…" } else { "加载更早评论" })
                        .on_click(move |_, w, cx| on_more(MineAction::LoadMore, w, cx)),
                ),
            );
        }
    }

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(p.bg)
        .child(toolbar)
        .when_some(status_text, |el, txt| {
            el.child(
                div()
                    .w_full()
                    .px_4()
                    .py_1()
                    .bg(if sync_running { p.accent_soft } else { p.chrome })
                    .border_b_1()
                    .border_color(p.line)
                    .text_xs()
                    .text_color(if sync_running { p.accent } else { p.ink_3 })
                    .child(txt),
            )
        })
        .when(!props.targets.is_empty(), |el| el.child(target_strip))
        .child(
            div()
                .id("mine-scroll")
                .flex_1()
                .w_full()
                .overflow_y_scrollbar()
                .child(list_col),
        )
        .into_any_element()
}
