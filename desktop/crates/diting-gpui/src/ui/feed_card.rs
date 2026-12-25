//! 动态流卡片、日期分组头与未读断点线。
//!
//! 正文与引用块使用 `gpui_component::text::TextView::markdown`，原生支持：
//! - 鼠标拖选划词 + Ctrl+C 复制
//! - 股票代码/名称高亮与点击跳转东方财富行情页
//! - 搜索关键词高亮

use std::path::PathBuf;

use diting_core::models::MessageEntry;
use gpui_kit::component::text::TextView;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;
use crate::utils::content::{format_time_hm, split_ctx, today_str, weekday_of};
use crate::utils::stock::IncrementalStockDict;

/// 动态流虚拟列表行模型（日期头 / 未读断点线 / 动态卡片 / 加载更多尾行）。
#[derive(Debug, Clone)]
pub enum FeedRow {
    DateHeader {
        date: String,
        count: usize,
        collapsed: bool,
    },
    UnreadDivider {
        time_label: String,
    },
    Item {
        entry: MessageEntry,
        user_color: Option<String>,
        is_new: bool,
        is_focused: bool,
        expanded: bool,
    },
    LoadMore {
        busy: bool,
        has_more: bool,
    },
}

pub enum FeedCardAction {
    ToggleDate(String),
    ToggleExpand(String),
    CopyText(String),
    OpenLink(String),
    OpenLightbox(Vec<String>, usize),
    LoadOlder,
}

const COLLAPSE_CHARS: usize = 240;

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut iter = s.chars();
    let taken: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        (format!("{taken}…"), true)
    } else {
        (taken, false)
    }
}

pub fn render_feed_row(
    row: &FeedRow,
    dense: bool,
    keyword: &str,
    stock_dict: &IncrementalStockDict,
    resolve_image: &impl Fn(&str) -> Option<PathBuf>,
    p: &DitingPalette,
    on_action: impl Fn(FeedCardAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    match row {
        FeedRow::DateHeader {
            date,
            count,
            collapsed,
        } => {
            let is_today = *date == today_str();
            let wd = weekday_of(date);
            let label = if is_today {
                format!("今天 · {date} {wd}")
            } else {
                format!("{date} {wd}")
            };
            let date_clone = date.clone();
            let on_toggle = on_action.clone();

            h_flex()
                .id(SharedString::from(format!("date-hdr-{date}")))
                .w_full()
                .px_4()
                .pt_3()
                .pb_1p5()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(move |_, w, cx| {
                    on_toggle(FeedCardAction::ToggleDate(date_clone.clone()), w, cx);
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(p.ink_3)
                        .child(if *collapsed { "▸" } else { "▾" }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_today { p.accent } else { p.ink_2 })
                        .child(label),
                )
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_xs()
                        .text_color(p.ink_3)
                        .child(format!("{count} 条")),
                )
                .child(div().flex_1().h(px(1.0)).bg(p.line))
                .into_any_element()
        }

        FeedRow::UnreadDivider { time_label } => h_flex()
            .w_full()
            .px_4()
            .py_2()
            .items_center()
            .gap_2()
            .child(div().flex_1().h(px(1.0)).bg(p.accent.opacity(0.45)))
            .child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(p.accent_soft)
                    .text_xs()
                    .text_color(p.accent)
                    .child(if time_label.is_empty() {
                        "上次看到这里".to_string()
                    } else {
                        format!("上次看到这里 · {time_label}")
                    }),
            )
            .child(div().flex_1().h(px(1.0)).bg(p.accent.opacity(0.45)))
            .into_any_element(),

        FeedRow::LoadMore { busy, has_more } => {
            let on_load = on_action.clone();
            div()
                .w_full()
                .px_4()
                .py_4()
                .flex()
                .items_center()
                .justify_center()
                .child(if *has_more {
                    div()
                        .id("feed-load-older")
                        .px_4()
                        .py_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(p.line_strong)
                        .bg(p.card)
                        .text_xs()
                        .text_color(p.ink_2)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(move |_, w, cx| on_load(FeedCardAction::LoadOlder, w, cx))
                        .child(if *busy { "加载中…" } else { "加载更早动态" })
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(p.ink_3)
                        .child("已加载全部历史")
                        .into_any_element()
                })
                .into_any_element()
        }

        FeedRow::Item {
            entry,
            user_color,
            is_new,
            is_focused,
            expanded,
        } => render_item_card(
            entry,
            user_color.as_deref(),
            *is_new,
            *is_focused,
            *expanded,
            dense,
            keyword,
            stock_dict,
            resolve_image,
            p,
            on_action,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_item_card(
    entry: &MessageEntry,
    user_color: Option<&str>,
    is_new: bool,
    is_focused: bool,
    expanded: bool,
    dense: bool,
    keyword: &str,
    stock_dict: &IncrementalStockDict,
    resolve_image: &impl Fn(&str) -> Option<PathBuf>,
    p: &DitingPalette,
    on_action: impl Fn(FeedCardAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let (k_fg, k_bg) = p.kind_colors(&entry.kind);
    let accent_color = user_color
        .and_then(crate::theme::parse_hex_color)
        .unwrap_or(p.accent);

    let split = split_ctx(&entry.content);
    let (display_body, is_long) = if expanded {
        (split.body.clone(), split.body.chars().count() > COLLAPSE_CHARS)
    } else {
        truncate_chars(&split.body, COLLAPSE_CHARS)
    };

    let body_md = stock_dict.to_rich_markdown(&display_body, keyword);
    let card_bg = if is_focused {
        p.sel
    } else if is_new {
        p.new_glow
    } else {
        p.card
    };

    let key_for_expand = entry.key.clone();
    let on_expand = on_action.clone();
    let copy_text = entry.content.clone();
    let on_copy = on_action.clone();
    let link = entry.link.clone();
    let on_link = on_action.clone();

    let pad_y = if dense { px(8.0) } else { px(12.0) };
    let pad_x = if dense { px(12.0) } else { px(14.0) };

    // 卡片头部：用户色点 + 昵称 + 类型徽章 + 股吧标的 + 时间 + 快捷操作
    let header = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .overflow_x_hidden()
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(accent_color),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_color)
                        .child(entry.name.clone()),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(k_bg)
                        .text_xs()
                        .text_color(k_fg)
                        .child(entry.kind.clone()),
                )
                .when(!entry.bar.is_empty() && entry.bar != "—", |el| {
                    el.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(p.hover)
                            .text_xs()
                            .text_color(p.ink_2)
                            .child(entry.bar.clone()),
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
                        .id(SharedString::from(format!("copy-{}", entry.key)))
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .text_xs()
                        .text_color(p.ink_3)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover).text_color(p.ink))
                        .on_click(move |_, w, cx| {
                            on_copy(FeedCardAction::CopyText(copy_text.clone()), w, cx);
                        })
                        .child("复制"),
                )
                .when(!link.is_empty(), |el| {
                    let l = link.clone();
                    el.child(
                        div()
                            .id(SharedString::from(format!("link-{}", entry.key)))
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .text_xs()
                            .text_color(p.ink_3)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover).text_color(p.accent))
                            .on_click(move |_, w, cx| {
                                on_link(FeedCardAction::OpenLink(l.clone()), w, cx);
                            })
                            .child("原文 ↗"),
                    )
                })
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_xs()
                        .text_color(p.ink_3)
                        .child(format_time_hm(&entry.time).to_string()),
                ),
        );

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .px(pad_x)
        .py(pad_y)
        .gap_1p5()
        .rounded_lg()
        .bg(card_bg)
        .border_1()
        .border_color(if is_focused { p.accent } else { p.line })
        .child(header);

    // 上下文行（如：评论《标题》 / 转发自 xxx）
    if let Some(ctx) = split.ctx {
        card = card.child(
            h_flex()
                .gap_1p5()
                .items_baseline()
                .text_xs()
                .text_color(p.ink_3)
                .child(div().font_weight(FontWeight::MEDIUM).child(ctx.label))
                .when(!ctx.title.is_empty(), |el| {
                    el.child(div().text_color(p.ink_2).child(format!("《{}》", ctx.title)))
                }),
        );
    }

    // 主正文（支持划词复制 + 股票高亮链接 + 搜索词高亮）
    if !body_md.is_empty() {
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .text_sm()
                .text_color(p.ink)
                .child(
                    TextView::markdown(
                        SharedString::from(format!("body-{}", entry.key)),
                        body_md,
                    )
                    .selectable(true),
                ),
        );
    }

    // 长文展开 / 收起按钮
    if is_long {
        card = card.child(
            div()
                .id(SharedString::from(format!("exp-{}", entry.key)))
                .text_xs()
                .text_color(p.accent)
                .cursor_pointer()
                .on_click(move |_, w, cx| {
                    on_expand(FeedCardAction::ToggleExpand(key_for_expand.clone()), w, cx);
                })
                .child(if expanded { "收起全文" } else { "展开全文" }),
        );
    }

    // 被回复的评论引用块
    if !entry.quote_text.is_empty() {
        let quote_md = stock_dict.to_rich_markdown(&entry.quote_text, keyword);
        card = card.child(
            v_flex()
                .w_full()
                .mt_1()
                .pl_2p5()
                .py_1()
                .border_l_2()
                .border_color(p.line_strong)
                .bg(p.hover)
                .rounded_r_sm()
                .gap_0p5()
                .when(!entry.quote_user.is_empty(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.ink_2)
                            .child(format!("回复 @{}", entry.quote_user)),
                    )
                })
                .child(
                    div().text_xs().text_color(p.ink_2).child(
                        TextView::markdown(
                            SharedString::from(format!("quote-{}", entry.key)),
                            quote_md,
                        )
                        .selectable(true),
                    ),
                ),
        );
    }

    // 配图缩略图条（合并正文图与引用图）
    let mut all_imgs: Vec<String> = entry.images.clone();
    for u in &entry.quote_images {
        if !all_imgs.contains(u) {
            all_imgs.push(u.clone());
        }
    }
    if !all_imgs.is_empty() {
        let mut strip = h_flex().w_full().mt_1().gap_2().flex_wrap();
        for (idx, url) in all_imgs.iter().enumerate() {
            let local = resolve_image(url);
            let urls_clone = all_imgs.clone();
            let on_img = on_action.clone();
            let thumb = div()
                .id(SharedString::from(format!("img-{}-{idx}", entry.key)))
                .w(px(88.0))
                .h(px(66.0))
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(p.line)
                .bg(p.hover)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, w, cx| {
                    on_img(FeedCardAction::OpenLightbox(urls_clone.clone(), idx), w, cx);
                })
                .child(if let Some(path) = local {
                    img(path)
                        .w(px(88.0))
                        .h(px(66.0))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(p.ink_3)
                        .child("图")
                        .into_any_element()
                });
            strip = strip.child(thumb);
        }
        card = card.child(strip);
    }

    div()
        .w_full()
        .min_w_0()
        .px_4()
        .py(if dense { px(3.0) } else { px(5.0) })
        .child(card)
        .into_any_element()
}
