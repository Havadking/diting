//! 动态流卡片（方案 A · 浮墨分栏）、电报紧凑扫盘流、日期分组头与未读断点线。
//!
//! 视图与层级双维度：
//! - **标准模式 (`dense = false`)**：左侧柔和单字色徽锚点 + 悬浮白卡，Hover 浮现复制/原文操作。
//! - **紧凑模式 (`dense = true`)**：去独立卡片外框的单行电报扫盘流（定宽对齐 + 股市红单行高亮），
//!   点击任意行可在原地展开完整阅读抽屉。
//! - **摘要 / 全文 (`expanded`)**：综合控制正文截断（92 字阈值）、引用块（单行微引文条 ↔ 完整对话块）、
//!   原帖上下文与配图尺寸（34×24 微图 ↔ 124×82 图集），并支持单条独立异或覆写。

use std::path::PathBuf;

use diting_core::models::MessageEntry;
use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{body_font_px, parse_hex_color, ui_scale, DitingPalette};
use crate::utils::content::{format_time_hm, split_ctx, today_str, user_initial, weekday_of};
use crate::utils::stock::{collapse_whitespace_single_line, IncrementalStockDict};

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
        avatar_path: Option<PathBuf>,
        is_new: bool,
        is_focused: bool,
        expanded: bool,
    },
    LoadMore {
        busy: bool,
        has_more: bool,
    },
    BottomSpacer,
}

pub enum FeedCardAction {
    ToggleDate(String),
    ToggleExpand(String),
    CopyText(String),
    OpenLink(String),
    OpenLightbox(Vec<String>, usize),
    LoadOlder,
}

/// 顶部常驻吸顶日期条展示数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickyDateInfo {
    pub date: String,
    pub count: usize,
    pub collapsed: bool,
}

/// 顶部常驻日期条交互动作。
pub enum StickyDateAction {
    ToggleDate(String),
    JumpToStart(String),
}

/// 根据当前虚拟列表视口顶部行下标推导所属日期信息。
///
/// - 当 `top_ix >= rows.len()`（`ListAlignment::Bottom` 贴底且无显式滚动锚点）时，回退取最后一个 `DateHeader`；
/// - 否则从 `top_ix` 向前寻找最近的 `DateHeader`；若视口顶部停在 `LoadMore` 行（前方无日期头），则向后取首个 `DateHeader`。
pub fn resolve_sticky_date(rows: &[FeedRow], top_ix: usize) -> Option<StickyDateInfo> {
    if rows.is_empty() {
        return None;
    }

    let extract = |row: &FeedRow| match row {
        FeedRow::DateHeader {
            date,
            count,
            collapsed,
        } => Some(StickyDateInfo {
            date: date.clone(),
            count: *count,
            collapsed: *collapsed,
        }),
        _ => None,
    };

    if top_ix >= rows.len() {
        return rows.iter().rev().find_map(extract);
    }

    rows[..=top_ix]
        .iter()
        .rev()
        .find_map(extract)
        .or_else(|| rows[top_ix..].iter().find_map(extract))
}

/// 查找指定日期「当天开始」对应的目标行下标：
/// 优先定位到该天第一条动态卡片（避免顶栏与列表日期头双行重叠），若无紧随卡片则回退到日期头本身。
pub fn date_start_row_index(rows: &[FeedRow], target_date: &str) -> Option<usize> {
    let date_ix = rows.iter().position(
        |r| matches!(r, FeedRow::DateHeader { date, .. } if date == target_date),
    )?;
    if matches!(rows.get(date_ix + 1), Some(FeedRow::Item { .. })) {
        Some(date_ix + 1)
    } else {
        Some(date_ix)
    }
}

/// 根据本帧实际 prepaint 渲染出的可见行几何边界，选出真正位于视口最顶边的行下标。
///
/// 解决 `ListAlignment::Bottom` 贴底或折叠当天时 `ListState::logical_scroll_top()` 退化为底部锚点
/// 而非视口顶边实际可见行的问题。忽略仅露出不足 6px 边缝的残留行与视口外焦点行。
pub fn pick_top_visible_row(
    row_bounds: &[(usize, Bounds<Pixels>)],
    vp_top: Pixels,
    vp_bottom: Pixels,
) -> Option<usize> {
    if row_bounds.is_empty() {
        return None;
    }
    let min_visible_margin = px(6.0);
    row_bounds
        .iter()
        .filter(|(_, b)| b.bottom() > vp_top + min_visible_margin && b.top() < vp_bottom)
        .map(|(ix, _)| *ix)
        .min()
        .or_else(|| {
            row_bounds
                .iter()
                .filter(|(_, b)| b.bottom() > vp_top && b.top() < vp_bottom)
                .map(|(ix, _)| *ix)
                .min()
        })
        .or_else(|| row_bounds.iter().map(|(ix, _)| *ix).min())
}

/// 渲染动态流顶部固定常驻的当前日期条（宣纸轻浮风：左侧日期可切换折叠/展开，右侧明确提供「↑ 当天开始」与「折叠/展开」按钮）。
#[allow(clippy::too_many_arguments)]
pub fn render_sticky_date_bar(
    info: &StickyDateInfo,
    dense: bool,
    zoom_pct: u16,
    ui_font_size: u16,
    p: &DitingPalette,
    on_action: impl Fn(StickyDateAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let u_scale = ui_scale(zoom_pct, ui_font_size);
    let bar_h = px((34.0 * u_scale).clamp(30.0, 44.0));
    let btn_h = px((24.0 * u_scale).clamp(22.0, 32.0));
    let text_px = px((12.5 * u_scale).clamp(11.0, 17.0));
    let sub_px = px((11.5 * u_scale).clamp(10.5, 16.0));
    let icon_sz = px((13.0 * u_scale).clamp(11.0, 17.0));

    let is_today = info.date == today_str();
    let wd = weekday_of(&info.date);
    let label = if is_today {
        format!("今天 · {} {wd}", info.date)
    } else {
        format!("{} {wd}", info.date)
    };

    let bg = if dense { p.card_subtle } else { p.card };
    let chev_icon = if info.collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let toggle_tip = if info.collapsed {
        "展开当天全部动态"
    } else {
        "折叠当天全部动态"
    };

    let date_left = info.date.clone();
    let on_left = on_action.clone();
    let date_jump = info.date.clone();
    let on_jump = on_action.clone();
    let date_toggle = info.date.clone();
    let on_toggle = on_action;
    let collapsed = info.collapsed;

    h_flex()
        .id("feed-sticky-date-bar")
        .w_full()
        .h(bar_h)
        .flex_shrink_0()
        .px_4()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(bg)
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .id("sticky-date-left")
                .h(btn_h)
                .px_1p5()
                .ml(px(-6.0))
                .gap_1p5()
                .items_center()
                .min_w_0()
                .overflow_x_hidden()
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .tooltip(move |w, cx| Tooltip::new(toggle_tip).build(w, cx))
                .on_click(move |_, w, cx| {
                    on_left(StickyDateAction::ToggleDate(date_left.clone()), w, cx);
                })
                .child(icon_svg(
                    chev_icon,
                    icon_sz,
                    if is_today { p.accent } else { p.ink_3 },
                ))
                .child(
                    div()
                        .text_size(text_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_today { p.accent } else { p.ink_2 })
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                )
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_size(sub_px)
                        .text_color(p.ink_3)
                        .flex_shrink_0()
                        .child(format!("{} 条", info.count)),
                ),
        )
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .flex_shrink_0()
                .child(
                    div()
                        .id("sticky-date-jump-start")
                        .h(btn_h)
                        .px_2()
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(p.line)
                        .bg(p.card)
                        .text_size(sub_px)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.ink_2)
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(p.hover)
                                .border_color(p.line_strong)
                                .text_color(p.ink)
                        })
                        .tooltip(|w, cx| Tooltip::new("跳转到当天第一条动态").build(w, cx))
                        .on_click(move |_, w, cx| {
                            on_jump(StickyDateAction::JumpToStart(date_jump.clone()), w, cx);
                        })
                        .child("↑ 当天开始"),
                )
                .child(
                    h_flex()
                        .id("sticky-date-toggle")
                        .h(btn_h)
                        .px_2()
                        .gap_1()
                        .rounded(px(6.0))
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(if collapsed { p.accent.opacity(0.35) } else { p.line })
                        .bg(if collapsed { p.accent_soft } else { p.card })
                        .text_size(sub_px)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if collapsed { p.accent } else { p.ink_2 })
                        .cursor_pointer()
                        .hover(move |s| {
                            if collapsed {
                                s.bg(p.accent_soft.opacity(0.85))
                            } else {
                                s.bg(p.hover)
                                    .border_color(p.line_strong)
                                    .text_color(p.ink)
                            }
                        })
                        .tooltip(move |w, cx| Tooltip::new(toggle_tip).build(w, cx))
                        .on_click(move |_, w, cx| {
                            on_toggle(StickyDateAction::ToggleDate(date_toggle.clone()), w, cx);
                        })
                        .child(icon_svg(
                            chev_icon,
                            px((12.0 * u_scale).clamp(10.5, 15.0)),
                            if collapsed { p.accent } else { p.ink_3 },
                        ))
                        .child(if collapsed { "展开" } else { "折叠" }),
                ),
        )
        .into_any_element()
}

const SUMMARY_BODY_CHARS: usize = 92;
const SUMMARY_QUOTE_CHARS: usize = 40;

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut iter = s.chars();
    let taken: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        (format!("{taken}…"), true)
    } else {
        (taken, false)
    }
}

/// 判断条目在标准摘要态下是否存在被折叠的内容（超长正文 / 较长引用 / 配图）。
fn has_expandable_details(body_chars: usize, quote_chars: usize, img_count: usize) -> bool {
    body_chars > SUMMARY_BODY_CHARS || quote_chars > SUMMARY_QUOTE_CHARS || img_count > 0
}

fn kind_short(kind: &str) -> &'static str {
    match kind {
        "发帖" | "推文" => "帖",
        "评论" => "评",
        "转发" | "转推" => "转",
        "追加" => "追",
        _ => "动",
    }
}

fn icon_svg(icon: IconName, sz: Pixels, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .flex_shrink_0()
        .size(sz)
        .text_color(color)
}

fn merge_all_images(entry: &MessageEntry) -> Vec<String> {
    let mut all: Vec<String> = entry.images.clone();
    for u in &entry.quote_images {
        if !all.contains(u) {
            all.push(u.clone());
        }
    }
    all
}

#[allow(clippy::too_many_arguments)]
pub fn render_feed_row(
    row: &FeedRow,
    dense: bool,
    zoom_pct: u16,
    ui_font_size: u16,
    body_font_size: u16,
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
                .pt(if dense { px(8.0) } else { px(12.0) })
                .pb(if dense { px(4.0) } else { px(6.0) })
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
            .py(if dense { px(5.0) } else { px(8.0) })
            .items_center()
            .gap_2()
            .child(div().flex_1().h(px(1.0)).bg(p.accent.opacity(0.35)))
            .child(
                div()
                    .px_2p5()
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
            .child(div().flex_1().h(px(1.0)).bg(p.accent.opacity(0.35)))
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

        FeedRow::BottomSpacer => div().w_full().h(px(48.0)).into_any_element(),

        FeedRow::Item {
            entry,
            user_color,
            avatar_path,
            is_new,
            is_focused,
            expanded,
        } => {
            if dense {
                render_compact_row_a(
                    entry,
                    user_color.as_deref(),
                    avatar_path.as_ref(),
                    *is_new,
                    *is_focused,
                    *expanded,
                    zoom_pct,
                    ui_font_size,
                    body_font_size,
                    keyword,
                    stock_dict,
                    resolve_image,
                    p,
                    on_action,
                )
            } else {
                render_standard_card_a(
                    entry,
                    user_color.as_deref(),
                    avatar_path.as_ref(),
                    *is_new,
                    *is_focused,
                    *expanded,
                    zoom_pct,
                    ui_font_size,
                    body_font_size,
                    keyword,
                    stock_dict,
                    resolve_image,
                    p,
                    on_action,
                )
            }
        }
    }
}

/// 渲染配图条：摘要态为 34×24 紧凑微缩略图，展开态为 124×82 大图画廊。
#[allow(clippy::too_many_arguments)]
fn render_image_strip(
    entry_key: &str,
    all_imgs: &[String],
    expanded: bool,
    scale: f32,
    sub_px: Pixels,
    resolve_image: &impl Fn(&str) -> Option<PathBuf>,
    p: &DitingPalette,
    on_action: impl Fn(FeedCardAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    if expanded {
        let thumb_w = px(124.0 * scale);
        let thumb_h = px(82.0 * scale);
        let mut strip = h_flex().w_full().mt_1p5().gap_2().flex_wrap();
        for (idx, url) in all_imgs.iter().enumerate() {
            let local = resolve_image(url);
            let urls_clone = all_imgs.to_vec();
            let on_img = on_action.clone();
            let thumb = div()
                .id(SharedString::from(format!("img-full-{entry_key}-{idx}")))
                .w(thumb_w)
                .h(thumb_h)
                .rounded(px(7.0))
                .overflow_hidden()
                .border_1()
                .border_color(p.line)
                .bg(p.card_subtle)
                .cursor_pointer()
                .hover(|s| s.border_color(p.accent))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    on_img(FeedCardAction::OpenLightbox(urls_clone.clone(), idx), w, cx);
                })
                .child(if let Some(path) = local {
                    img(path)
                        .w(thumb_w)
                        .h(thumb_h)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    icon_svg(IconName::Image, px(16.0), p.ink_3).into_any_element()
                });
            strip = strip.child(thumb);
        }
        strip.into_any_element()
    } else {
        let thumb_w = px(34.0 * scale);
        let thumb_h = px(24.0 * scale);
        let mut strip = h_flex().w_full().mt_1().gap_1p5().items_center().flex_wrap();
        for (idx, url) in all_imgs.iter().take(4).enumerate() {
            let local = resolve_image(url);
            let urls_clone = all_imgs.to_vec();
            let on_img = on_action.clone();
            let thumb = div()
                .id(SharedString::from(format!("img-mini-{entry_key}-{idx}")))
                .w(thumb_w)
                .h(thumb_h)
                .rounded(px(4.0))
                .overflow_hidden()
                .border_1()
                .border_color(p.line)
                .bg(p.card_subtle)
                .cursor_pointer()
                .hover(|s| s.border_color(p.accent))
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    on_img(FeedCardAction::OpenLightbox(urls_clone.clone(), idx), w, cx);
                })
                .child(if let Some(path) = local {
                    img(path)
                        .w(thumb_w)
                        .h(thumb_h)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    icon_svg(IconName::Image, px(11.0), p.ink_3).into_any_element()
                });
            strip = strip.child(thumb);
        }
        strip
            .child(
                div()
                    .ml_0p5()
                    .text_size(sub_px)
                    .text_color(p.ink_3)
                    .child(format!("{} 张配图", all_imgs.len())),
            )
            .into_any_element()
    }
}

/// 方案 A · 标准模式浮墨卡片（柔和单字色徽锚点 + 轻悬浮白卡 + Hover 浮现操作）。
#[allow(clippy::too_many_arguments)]
fn render_standard_card_a(
    entry: &MessageEntry,
    user_color: Option<&str>,
    avatar_path: Option<&PathBuf>,
    is_new: bool,
    is_focused: bool,
    expanded: bool,
    zoom_pct: u16,
    ui_font_size: u16,
    body_font_size: u16,
    keyword: &str,
    stock_dict: &IncrementalStockDict,
    resolve_image: &impl Fn(&str) -> Option<PathBuf>,
    p: &DitingPalette,
    on_action: impl Fn(FeedCardAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let scale = zoom_pct.clamp(75, 150) as f32 / 100.0;
    let u_scale = ui_scale(zoom_pct, ui_font_size);
    let body_raw = body_font_px(zoom_pct, body_font_size);
    let body_px = px(body_raw);
    let quote_px = px((body_raw - 1.0).max(11.5));
    let author_px = px(14.0 * u_scale);
    let sub_px = px(12.0 * u_scale);
    let icon_sz = px((12.0 * u_scale).clamp(11.0, 16.0));
    let avatar_sz = px((30.0 * u_scale.clamp(0.88, 1.25)).round());

    let (k_fg, _) = p.kind_colors(&entry.kind);
    let accent_color = user_color.and_then(parse_hex_color).unwrap_or(p.accent);
    let avatar_bg = accent_color.opacity(if p.is_dark { 0.20 } else { 0.13 });

    let split = split_ctx(&entry.content);
    let body_chars = split.body.chars().count();
    let quote_chars = entry.quote_text.chars().count();
    let all_imgs = merge_all_images(entry);
    let is_long_body = body_chars > SUMMARY_BODY_CHARS;
    let can_toggle = has_expandable_details(body_chars, quote_chars, all_imgs.len());

    let display_body = if expanded || !is_long_body {
        split.body.clone()
    } else {
        truncate_chars(&split.body, SUMMARY_BODY_CHARS).0
    };
    let body_md = stock_dict.to_rich_markdown(&display_body, keyword);

    let card_bg = if is_focused {
        p.sel
    } else if is_new {
        p.new_glow
    } else {
        p.card
    };
    let card_border = if is_focused {
        p.accent
    } else if is_new {
        p.new_border
    } else {
        p.line
    };

    let card_group = SharedString::from(format!("card-a-{}", entry.key));
    let key_for_expand = entry.key.clone();
    let on_expand = on_action.clone();
    let copy_text = entry.content.clone();
    let on_copy = on_action.clone();
    let link = entry.link.clone();
    let on_link = on_action.clone();

    // 卡片头部：作者（主墨色）+ 类型纯语义色字 + 轻标的；右侧 Hover 浮现复制/原文 + 等宽时间
    let hover_actions = h_flex()
        .gap_0p5()
        .items_center()
        .opacity(0.0)
        .group_hover(card_group.clone(), |s| s.opacity(1.0))
        .child(
            h_flex()
                .id(SharedString::from(format!("copy-{}", entry.key)))
                .gap_1()
                .px_1p5()
                .py_0p5()
                .rounded(px(5.0))
                .items_center()
                .text_size(sub_px)
                .text_color(p.ink_3)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .on_click(move |_, w, cx| {
                    on_copy(FeedCardAction::CopyText(copy_text.clone()), w, cx);
                })
                .child(icon_svg(IconName::Copy, icon_sz, p.ink_3))
                .child("复制"),
        )
        .when(!link.is_empty(), |el| {
            let l = link.clone();
            el.child(
                h_flex()
                    .id(SharedString::from(format!("link-{}", entry.key)))
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(5.0))
                    .items_center()
                    .text_size(sub_px)
                    .text_color(p.ink_3)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover).text_color(p.accent))
                    .on_click(move |_, w, cx| {
                        on_link(FeedCardAction::OpenLink(l.clone()), w, cx);
                    })
                    .child(icon_svg(IconName::ArrowUpRight, icon_sz, p.ink_3))
                    .child("原文"),
            )
        });

    let header = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_baseline()
                .min_w_0()
                .overflow_x_hidden()
                .child(
                    div()
                        .text_size(author_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(entry.name.clone()),
                )
                .child(
                    div()
                        .text_size(sub_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(k_fg)
                        .child(entry.kind.clone()),
                )
                .when(!entry.bar.is_empty() && entry.bar != "—", |el| {
                    el.child(
                        div()
                            .text_size(sub_px)
                            .text_color(p.ink_3)
                            .child(entry.bar.clone()),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .flex_shrink_0()
                .child(hover_actions)
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_size(sub_px)
                        .text_color(p.ink_3)
                        .child(format_time_hm(&entry.time).to_string()),
                ),
        );

    let mut main_col = v_flex()
        .flex_1()
        .min_w_0()
        .overflow_x_hidden()
        .gap(px(5.0 * scale))
        .child(header);

    // 上下文行（如：评论《标题》 / 转发自 xxx），摘要态折叠不抢戏，全文态完整展示
    if expanded {
        if let Some(ctx) = split.ctx {
            let title_md = if ctx.title.is_empty() {
                String::new()
            } else {
                stock_dict.to_rich_markdown(&format!("《{}》", ctx.title), keyword)
            };
            main_col = main_col.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .items_baseline()
                    .text_size(sub_px)
                    .text_color(p.ink_3)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(ctx.label),
                    )
                    .when(!title_md.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(sub_px)
                                .text_color(p.ink_2)
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!("ctx-{}", entry.key)),
                                        title_md,
                                    )
                                    .selectable(true),
                                ),
                        )
                    }),
            );
        }
    }

    // 主正文（支持划词复制 + 股票红字跳转 + 搜索词高亮）
    if !body_md.is_empty() {
        main_col = main_col.child(
            div()
                .w_full()
                .min_w_0()
                .text_size(body_px)
                .line_height(relative(1.62))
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

    // 引用块：摘要态压成单行可点击微引文条；全文态展开完整多行对话引用
    if !entry.quote_text.is_empty() {
        if expanded {
            let quote_md = stock_dict.to_rich_markdown(&entry.quote_text, keyword);
            main_col = main_col.child(
                v_flex()
                    .w_full()
                    .mt_0p5()
                    .px_3()
                    .py_2()
                    .border_l_2()
                    .border_color(p.line_strong)
                    .bg(p.quote_bg)
                    .rounded_r(px(7.0))
                    .gap_0p5()
                    .when(!entry.quote_user.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(sub_px)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.ink_3)
                                .child(format!("回复 @{}", entry.quote_user)),
                        )
                    })
                    .child(
                        div()
                            .text_size(quote_px)
                            .line_height(relative(1.54))
                            .text_color(p.ink_2)
                            .child(
                                TextView::markdown(
                                    SharedString::from(format!("quote-{}", entry.key)),
                                    quote_md,
                                )
                                .selectable(true),
                            ),
                    ),
            );
        } else {
            let quote_one_line = collapse_whitespace_single_line(&entry.quote_text);
            let q_key = entry.key.clone();
            let on_q_expand = on_action.clone();
            main_col = main_col.child(
                h_flex()
                    .id(SharedString::from(format!("qmini-{}", entry.key)))
                    .w_full()
                    .min_w_0()
                    .px_2p5()
                    .py(px(4.5))
                    .gap_1p5()
                    .items_center()
                    .rounded(px(6.0))
                    .bg(p.quote_bg)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(move |_, w, cx| {
                        on_q_expand(FeedCardAction::ToggleExpand(q_key.clone()), w, cx);
                    })
                    .child(icon_svg(IconName::Reply, icon_sz, p.ink_3))
                    .when(!entry.quote_user.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .text_size(sub_px)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.ink_2)
                                .child(format!("@{}", entry.quote_user)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_x_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sub_px)
                            .text_color(p.ink_3)
                            .child(quote_one_line),
                    ),
            );
        }
    }

    // 配图缩略图条（摘要态 34×24 微图 / 展开态 124×82 画廊）
    if !all_imgs.is_empty() {
        main_col = main_col.child(render_image_strip(
            &entry.key,
            &all_imgs,
            expanded,
            scale,
            sub_px,
            resolve_image,
            p,
            on_action.clone(),
        ));
    }

    // 展开 / 收起链接：仅当存在折叠内容时显示，避免短评论出现冗余按钮
    if can_toggle {
        let toggle_label = if expanded {
            "收起".to_string()
        } else if is_long_body {
            format!("展开全文（{body_chars} 字）")
        } else {
            "展开详情".to_string()
        };
        main_col = main_col.child(
            h_flex().mt_0p5().child(
                div()
                    .id(SharedString::from(format!("exp-{}", entry.key)))
                    .px_1()
                    .ml(px(-4.0))
                    .rounded(px(4.0))
                    .text_size(sub_px)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.accent_soft))
                    .on_click(move |_, w, cx| {
                        on_expand(FeedCardAction::ToggleExpand(key_for_expand.clone()), w, cx);
                    })
                    .child(toggle_label),
            ),
        );
    }

    // 左锚点头像（已抓取则展示真实圆角头像，未命中时平滑回退单字色徽）
    let avatar: AnyElement = if let Some(path) = avatar_path {
        div()
            .w(avatar_sz)
            .h(avatar_sz)
            .mt(px(1.0))
            .flex_shrink_0()
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(avatar_bg)
            .border_1()
            .border_color(accent_color.opacity(if p.is_dark { 0.42 } else { 0.28 }))
            .child(
                img(path.clone())
                    .size_full()
                    .rounded(px(7.0))
                    .object_fit(ObjectFit::Cover),
            )
            .into_any_element()
    } else {
        div()
            .w(avatar_sz)
            .h(avatar_sz)
            .mt(px(1.0))
            .flex_shrink_0()
            .rounded(px(8.0))
            .bg(avatar_bg)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((13.0 * u_scale).clamp(11.0, 18.0)))
            .font_weight(FontWeight::BOLD)
            .text_color(accent_color)
            .child(user_initial(&entry.name))
            .into_any_element()
    };

    let pad_y = px(13.0 * scale);
    let pad_x = px(16.0 * scale);

    let card = h_flex()
        .group(card_group)
        .w_full()
        .min_w_0()
        .items_start()
        .gap(px(11.0 * scale))
        .px(pad_x)
        .py(pad_y)
        .rounded(px(10.0))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .shadow_xs()
        .when(!is_focused && !is_new, |el| {
            el.hover(|s| s.bg(p.card_hover).border_color(p.line_strong))
        })
        .child(avatar)
        .child(main_col);

    div()
        .w_full()
        .min_w_0()
        .px_4()
        .py(px(4.0))
        .child(card)
        .into_any_element()
}

/// 方案 A · 紧凑电报扫盘流（无独立卡片外框，单行定宽对齐 + 点击原地展开完整详情）。
#[allow(clippy::too_many_arguments)]
fn render_compact_row_a(
    entry: &MessageEntry,
    user_color: Option<&str>,
    avatar_path: Option<&PathBuf>,
    is_new: bool,
    is_focused: bool,
    expanded: bool,
    zoom_pct: u16,
    ui_font_size: u16,
    body_font_size: u16,
    keyword: &str,
    stock_dict: &IncrementalStockDict,
    resolve_image: &impl Fn(&str) -> Option<PathBuf>,
    p: &DitingPalette,
    on_action: impl Fn(FeedCardAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let scale = zoom_pct.clamp(75, 150) as f32 / 100.0;
    let u_scale = ui_scale(zoom_pct, ui_font_size);
    let body_raw = body_font_px(zoom_pct, body_font_size);
    let row_body_px = px((body_raw - 1.0).clamp(11.5, 20.0));
    let detail_body_px = px((body_raw - 0.5).clamp(12.0, 22.0));
    let quote_px = px((body_raw - 1.5).max(11.0));
    let sub_px = px((12.0 * u_scale).clamp(10.5, 16.0));
    let mini_px = px((11.0 * u_scale).clamp(10.0, 15.0));
    let icon_sz = px((12.0 * u_scale).clamp(10.5, 15.0));

    let (k_fg, k_bg) = p.kind_colors(&entry.kind);
    let accent_color = user_color.and_then(parse_hex_color).unwrap_or(p.accent);
    let split = split_ctx(&entry.content);
    let all_imgs = merge_all_images(entry);

    let time_col_w = px((44.0 * u_scale).round());
    let author_col_w = px((122.0 * u_scale).round());
    let kind_col_w = px((20.0 * u_scale).round());
    let detail_indent_l = px((16.0 + 44.0 * u_scale + 9.0 + 122.0 * u_scale + 9.0 + 20.0 * u_scale + 9.0).round());

    let row_bg = if is_focused {
        p.sel
    } else if expanded {
        p.card_subtle
    } else if is_new {
        p.new_glow
    } else {
        p.card
    };

    // 构造单行摘要内容：展开态不重复正文，仅柔显原帖上下文；收起态展示股市红高亮单行摘要 + 尾部微引文
    let snippet_el: AnyElement = if expanded {
        let ctx_line = match &split.ctx {
            Some(ctx) if !ctx.title.is_empty() => format!("{}《{}》", ctx.label, ctx.title),
            Some(ctx) => ctx.label.clone(),
            None => String::new(),
        };
        div()
            .flex_1()
            .min_w_0()
            .overflow_x_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(sub_px)
            .text_color(p.ink_3)
            .child(ctx_line)
            .into_any_element()
    } else {
        let (mut text, mut runs) =
            stock_dict.to_inline_styled_runs(&split.body, keyword, p.stock_red, p.warn_soft);
        if !entry.quote_text.is_empty() {
            let q_clean = collapse_whitespace_single_line(&entry.quote_text);
            let suffix = if entry.quote_user.is_empty() {
                format!("  ↩ {q_clean}")
            } else {
                format!("  ↩ @{}: {q_clean}", entry.quote_user)
            };
            let s_start = text.len();
            text.push_str(&suffix);
            let s_end = text.len();
            runs.push((
                s_start..s_end,
                HighlightStyle {
                    color: Some(p.ink_3),
                    ..Default::default()
                },
            ));
        }
        div()
            .flex_1()
            .min_w_0()
            .overflow_x_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(row_body_px)
            .text_color(p.ink)
            .child(StyledText::new(text).with_highlights(runs))
            .into_any_element()
    };

    let key_row_click = entry.key.clone();
    let on_row_toggle = on_action.clone();

    let top_line = h_flex()
        .id(SharedString::from(format!("cmp-row-{}", entry.key)))
        .w_full()
        .min_w_0()
        .px_4()
        .py(px(6.5 * scale))
        .gap(px(9.0))
        .items_center()
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .on_click(move |_, w, cx| {
            on_row_toggle(FeedCardAction::ToggleExpand(key_row_click.clone()), w, cx);
        })
        // 1. 等宽时间
        .child(
            div()
                .w(time_col_w)
                .flex_shrink_0()
                .font_family("JetBrains Mono")
                .text_size(sub_px)
                .text_color(p.ink_3)
                .child(format_time_hm(&entry.time).to_string()),
        )
        // 2. 头像/色点 + 作者名（定宽省略）
        .child({
            let compact_av_sz = px((17.0 * u_scale.clamp(0.9, 1.2)).round());
            let author_mark: AnyElement = if let Some(path) = avatar_path {
                div()
                    .w(compact_av_sz)
                    .h(compact_av_sz)
                    .rounded_full()
                    .overflow_hidden()
                    .flex_shrink_0()
                    .border_1()
                    .border_color(accent_color.opacity(if p.is_dark { 0.50 } else { 0.35 }))
                    .child(
                        img(path.clone())
                            .size_full()
                            .rounded_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element()
            } else {
                div()
                    .w(compact_av_sz)
                    .h(compact_av_sz)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(accent_color))
                    .into_any_element()
            };
            h_flex()
                .w(author_col_w)
                .flex_shrink_0()
                .gap(px(6.0))
                .items_center()
                .overflow_x_hidden()
                .child(author_mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_x_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px((12.5 * u_scale).clamp(11.0, 17.0)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(entry.name.clone()),
                )
        })
        // 3. 1 字柔和语义微印章
        .child(
            div()
                .w(kind_col_w)
                .h(px((18.0 * u_scale).round()))
                .flex_shrink_0()
                .rounded(px(4.0))
                .bg(k_bg)
                .flex()
                .items_center()
                .justify_center()
                .text_size(mini_px)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(k_fg)
                .child(kind_short(&entry.kind)),
        )
        // 4. 弹性单行核心摘要 / 原帖上下文
        .child(snippet_el)
        // 5. 右侧元信息：配图数量 + 吧名 + 展开指示箭头
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_shrink_0()
                .when(!all_imgs.is_empty(), |el| {
                    el.child(
                        h_flex()
                            .gap(px(3.0))
                            .items_center()
                            .text_size(mini_px)
                            .text_color(p.ink_3)
                            .child(icon_svg(IconName::Image, icon_sz, p.ink_3))
                            .child(all_imgs.len().to_string()),
                    )
                })
                .when(!entry.bar.is_empty() && entry.bar != "—", |el| {
                    el.child(
                        div()
                            .max_w(px((84.0 * u_scale).round()))
                            .overflow_x_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(mini_px)
                            .text_color(p.ink_3)
                            .child(entry.bar.clone()),
                    )
                })
                .child(icon_svg(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    icon_sz,
                    if expanded { p.accent } else { p.ink_3 },
                )),
        );

    let mut container = v_flex()
        .w_full()
        .min_w_0()
        .bg(row_bg)
        .border_b_1()
        .border_color(p.line)
        .child(top_line);

    // 原地展开详情抽屉
    if expanded {
        let body_md = stock_dict.to_rich_markdown(&split.body, keyword);
        let copy_text = entry.content.clone();
        let on_copy = on_action.clone();
        let link = entry.link.clone();
        let on_link = on_action.clone();
        let key_close = entry.key.clone();
        let on_close = on_action.clone();

        let mut detail = v_flex()
            .w_full()
            .min_w_0()
            .pl(detail_indent_l)
            .pr_4()
            .pt_0p5()
            .pb_3()
            .gap_1p5();

        if !body_md.is_empty() {
            detail = detail.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(detail_body_px)
                    .line_height(relative(1.60))
                    .text_color(p.ink)
                    .child(
                        TextView::markdown(
                            SharedString::from(format!("cmp-body-{}", entry.key)),
                            body_md,
                        )
                        .selectable(true),
                    ),
            );
        }

        if !entry.quote_text.is_empty() {
            let quote_md = stock_dict.to_rich_markdown(&entry.quote_text, keyword);
            detail = detail.child(
                v_flex()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .border_l_2()
                    .border_color(p.line_strong)
                    .bg(p.quote_bg)
                    .rounded_r(px(6.0))
                    .gap_0p5()
                    .when(!entry.quote_user.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(mini_px)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink_2)
                                .child(format!("@{}", entry.quote_user)),
                        )
                    })
                    .child(
                        div()
                            .text_size(quote_px)
                            .line_height(relative(1.50))
                            .text_color(p.ink_2)
                            .child(
                                TextView::markdown(
                                    SharedString::from(format!("cmp-quote-{}", entry.key)),
                                    quote_md,
                                )
                                .selectable(true),
                            ),
                    ),
            );
        }

        if !all_imgs.is_empty() {
            detail = detail.child(render_image_strip(
                &entry.key,
                &all_imgs,
                true,
                scale,
                sub_px,
                resolve_image,
                p,
                on_action.clone(),
            ));
        }

        detail = detail.child(
            h_flex()
                .w_full()
                .mt_0p5()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            h_flex()
                                .id(SharedString::from(format!("cmp-copy-{}", entry.key)))
                                .gap_1()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(5.0))
                                .items_center()
                                .text_size(sub_px)
                                .text_color(p.ink_3)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover).text_color(p.ink))
                                .on_click(move |_, w, cx| {
                                    on_copy(FeedCardAction::CopyText(copy_text.clone()), w, cx);
                                })
                                .child(icon_svg(IconName::Copy, icon_sz, p.ink_3))
                                .child("复制"),
                        )
                        .when(!link.is_empty(), |el| {
                            let l = link.clone();
                            el.child(
                                h_flex()
                                    .id(SharedString::from(format!("cmp-link-{}", entry.key)))
                                    .gap_1()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .items_center()
                                    .text_size(sub_px)
                                    .text_color(p.ink_3)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover).text_color(p.accent))
                                    .on_click(move |_, w, cx| {
                                        on_link(FeedCardAction::OpenLink(l.clone()), w, cx);
                                    })
                                    .child(icon_svg(IconName::ArrowUpRight, icon_sz, p.ink_3))
                                    .child("原文"),
                            )
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cmp-close-{}", entry.key)))
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.0))
                        .text_size(sub_px)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.accent)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.accent_soft))
                        .on_click(move |_, w, cx| {
                            on_close(FeedCardAction::ToggleExpand(key_close.clone()), w, cx);
                        })
                        .child("收起"),
                ),
        );

        container = container.child(detail);
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        date_start_row_index, has_expandable_details, kind_short, pick_top_visible_row,
        resolve_sticky_date, truncate_chars, FeedRow, StickyDateInfo, SUMMARY_BODY_CHARS,
        SUMMARY_QUOTE_CHARS,
    };
    use diting_core::models::MessageEntry;
    use gpui_kit::{point, px, size, Bounds};

    fn sample_item(key: &str, time: &str) -> FeedRow {
        FeedRow::Item {
            entry: MessageEntry {
                key: key.to_string(),
                name: "测试用户".to_string(),
                kind: "评论".to_string(),
                icon: String::new(),
                time: time.to_string(),
                content: "测试正文".to_string(),
                bar: "测试吧".to_string(),
                link: String::new(),
                quote_user: String::new(),
                quote_text: String::new(),
                quote_images: Vec::new(),
                images: Vec::new(),
            },
            user_color: None,
            avatar_path: None,
            is_new: false,
            is_focused: false,
            expanded: false,
        }
    }

    #[test]
    fn test_summary_truncation_and_expandable_detection() {
        let short = "电池还能玩好几天";
        let (out, trunc) = truncate_chars(short, SUMMARY_BODY_CHARS);
        assert!(!trunc);
        assert_eq!(out, short);

        let long: String = "测".repeat(SUMMARY_BODY_CHARS + 10);
        let (out_l, trunc_l) = truncate_chars(&long, SUMMARY_BODY_CHARS);
        assert!(trunc_l);
        assert_eq!(out_l.chars().count(), SUMMARY_BODY_CHARS + 1);

        // 短评 + 短引用 + 无图：不显示多余的「展开详情」按钮
        assert!(!has_expandable_details(28, 25, 0));
        // 长文 / 长引用 / 有配图：均应触发可展开
        assert!(has_expandable_details(SUMMARY_BODY_CHARS + 1, 0, 0));
        assert!(has_expandable_details(20, SUMMARY_QUOTE_CHARS + 1, 0));
        assert!(has_expandable_details(10, 0, 1));
    }

    #[test]
    fn test_kind_short_mapping() {
        assert_eq!(kind_short("发帖"), "帖");
        assert_eq!(kind_short("评论"), "评");
        assert_eq!(kind_short("转发"), "转");
        assert_eq!(kind_short("追加"), "追");
    }

    #[test]
    fn test_resolve_sticky_date_tracks_viewport_and_bottom_alignment() {
        assert_eq!(resolve_sticky_date(&[], 0), None);

        let rows = vec![
            FeedRow::LoadMore {
                busy: false,
                has_more: true,
            },
            FeedRow::DateHeader {
                date: "2026-12-25".into(),
                count: 2,
                collapsed: false,
            },
            sample_item("k1", "2026-12-25 09:30:00"),
            sample_item("k2", "2026-12-25 14:20:00"),
            FeedRow::DateHeader {
                date: "2026-12-26".into(),
                count: 1,
                collapsed: false,
            },
            sample_item("k3", "2026-12-26 10:00:00"),
            FeedRow::UnreadDivider {
                time_label: "10:00".into(),
            },
            FeedRow::BottomSpacer,
        ];

        // 停在 LoadMore（index 0）时向后取首个日期头
        assert_eq!(
            resolve_sticky_date(&rows, 0),
            Some(StickyDateInfo {
                date: "2026-12-25".into(),
                count: 2,
                collapsed: false,
            })
        );
        // 停在 12-25 日期头或卡片上均解析为 12-25
        assert_eq!(
            resolve_sticky_date(&rows, 1).unwrap().date,
            "2026-12-25"
        );
        assert_eq!(
            resolve_sticky_date(&rows, 3).unwrap().date,
            "2026-12-25"
        );
        // 跨入 12-26 后解析为 12-26（含未读分隔线与底部留白）
        assert_eq!(
            resolve_sticky_date(&rows, 4).unwrap().date,
            "2026-12-26"
        );
        assert_eq!(
            resolve_sticky_date(&rows, 6).unwrap().date,
            "2026-12-26"
        );
        // ListAlignment::Bottom 贴底态（top_ix == rows.len()）回退取最新一天
        assert_eq!(
            resolve_sticky_date(&rows, rows.len()),
            Some(StickyDateInfo {
                date: "2026-12-26".into(),
                count: 1,
                collapsed: false,
            })
        );
    }

    #[test]
    fn test_date_start_row_index_prefers_first_item_and_handles_collapsed() {
        let rows = vec![
            FeedRow::LoadMore {
                busy: false,
                has_more: false,
            },
            FeedRow::DateHeader {
                date: "2026-12-25".into(),
                count: 2,
                collapsed: true,
            },
            FeedRow::DateHeader {
                date: "2026-12-26".into(),
                count: 2,
                collapsed: false,
            },
            sample_item("k1", "2026-12-26 09:00:00"),
            sample_item("k2", "2026-12-26 11:00:00"),
            FeedRow::BottomSpacer,
        ];

        // 折叠态无紧随 Item，回退到 DateHeader 本身
        assert_eq!(date_start_row_index(&rows, "2026-12-25"), Some(1));
        // 展开态精准落在当天第一条卡片顶部（DateHeader 下一行）
        assert_eq!(date_start_row_index(&rows, "2026-12-26"), Some(3));
        assert_eq!(date_start_row_index(&rows, "2026-12-27"), None);
    }

    #[test]
    fn test_pick_top_visible_row_tracks_actual_viewport_top() {
        let mk = |y: f32, h: f32| Bounds {
            origin: point(px(0.0), px(y)),
            size: size(px(800.0), px(h)),
        };

        // 视口 [100, 700]：顶部是昨天的卡片（row 10..13），底部是折叠后的今天（row 14）
        let visible = vec![
            (4, mk(-200.0, 120.0)),  // 视口外焦点行，应被忽略
            (10, mk(20.0, 83.0)),    // 底部仅露出 3px（103 <= 106），应跳过
            (11, mk(103.0, 140.0)),  // 实际视口顶边主卡片
            (12, mk(243.0, 140.0)),
            (14, mk(620.0, 32.0)),   // 底部折叠的今天标题行
        ];
        assert_eq!(pick_top_visible_row(&visible, px(100.0), px(700.0)), Some(11));

        // 若顶卡片露出超过 6px（如露出 25px），则归属该卡片
        let partial_top = vec![
            (10, mk(20.0, 105.0)),   // 底部在 125 > 106，明确可见
            (11, mk(125.0, 140.0)),
        ];
        assert_eq!(
            pick_top_visible_row(&partial_top, px(100.0), px(700.0)),
            Some(10)
        );

        assert_eq!(pick_top_visible_row(&[], px(100.0), px(700.0)), None);
    }
}
