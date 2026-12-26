//! 「我的评论」视图（方案二 · Master-Detail 分屏：顶部精简筛选条 + 左侧按日分组高密度列表 + 右侧对话上下文检视器）。

use diting_core::db::my_replies::{MyReplyEntry, MyReplyTarget, MySyncMeta, MySyncState};
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{body_font_px, ui_scale, DitingPalette};
use crate::utils::content::weekday_of;

pub enum MineAction {
    Sync { full: bool },
    CancelSync,
    SelectTarget(Option<String>),
    SelectItem(String),
    ToggleTargetPicker,
    ToggleUidEdit,
    LoadMore,
    CopyText(String),
    OpenLink(String),
}

pub struct MineViewProps<'a> {
    pub uid_input: &'a Entity<InputState>,
    pub uid_text: &'a str,
    pub uid_editing: bool,
    pub search_input: &'a Entity<InputState>,
    pub items: &'a [MyReplyEntry],
    pub selected_key: Option<&'a str>,
    pub total: u64,
    pub matched: u64,
    pub has_more: bool,
    pub loading_more: bool,
    pub targets: &'a [MyReplyTarget],
    pub selected_target: Option<&'a str>,
    pub target_picker_open: bool,
    pub meta: Option<&'a MySyncMeta>,
    pub sync_state: &'a MySyncState,
    pub zoom_pct: u16,
    pub ui_font_size: u16,
    pub body_font_size: u16,
    pub palette: &'a DitingPalette,
}

/// 清理东财接口偶发混入的原始 HTML 标签（如 `<a href="...">@美味的姐</a>`）。
fn strip_html_tags(raw: &str) -> String {
    if !raw.contains('<') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    let mut chars = clean.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub fn render_mine_view(
    props: MineViewProps<'_>,
    on_action: impl Fn(MineAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let scale = ui_scale(props.zoom_pct, props.ui_font_size);
    let body_raw = body_font_px(props.zoom_pct, props.body_font_size);
    let body_px = px(body_raw);
    let quote_px = px((body_raw - 1.0).max(11.5));
    let title_px = px(body_raw + 1.5);
    let sub_px = px(12.5 * scale);
    let xs_px = px(11.5 * scale);

    let on_sync = on_action.clone();
    let on_full = on_action.clone();
    let on_cancel = on_action.clone();
    let on_toggle_picker = on_action.clone();
    let on_clear_target = on_action.clone();
    let on_toggle_uid = on_action.clone();
    let on_all_t = on_action.clone();
    let on_more = on_action.clone();

    let sync_running = props.sync_state.running;
    let show_uid_input = props.uid_editing || props.uid_text.trim().is_empty();

    let target_btn_label = match props.selected_target {
        Some(t) => {
            let cnt = props
                .targets
                .iter()
                .find(|x| x.user == t)
                .map(|x| x.count)
                .unwrap_or(0);
            format!("{t} ({cnt}) ▾")
        }
        None => format!("全部回复对象 ({}) ▾", props.total),
    };

    // 1. 顶部精简工具条
    let toolbar = h_flex()
        .w_full()
        .h(px(48.0))
        .px_4()
        .gap_2p5()
        .items_center()
        .justify_between()
        .bg(p.card)
        .border_b_1()
        .border_color(p.line)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().w(px(240.0)).child(Input::new(props.search_input).small()))
                .when(!props.targets.is_empty(), |row| {
                    row.child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("mine-target-btn")
                                    .h(px(30.0))
                                    .px_2p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(if props.selected_target.is_some()
                                        || props.target_picker_open
                                    {
                                        p.accent
                                    } else {
                                        p.line
                                    })
                                    .bg(if props.selected_target.is_some() {
                                        p.accent_soft
                                    } else {
                                        p.card
                                    })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(sub_px)
                                    .text_color(if props.selected_target.is_some() {
                                        p.accent
                                    } else {
                                        p.ink_2
                                    })
                                    .hover(|s| s.bg(p.hover))
                                    .on_click(move |_, w, cx| {
                                        on_toggle_picker(MineAction::ToggleTargetPicker, w, cx)
                                    })
                                    .child(target_btn_label),
                            )
                            .when(props.selected_target.is_some(), |r| {
                                r.child(
                                    div()
                                        .id("mine-target-clear")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_size(xs_px)
                                        .text_color(p.ink_3)
                                        .hover(|s| s.text_color(p.ink))
                                        .on_click(move |_, w, cx| {
                                            on_clear_target(MineAction::SelectTarget(None), w, cx)
                                        })
                                        .child("清除"),
                                )
                            }),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_size(xs_px)
                        .text_color(p.ink_3)
                        .child(format!("命中 {} / 共 {} 条", props.matched, props.total)),
                )
                .when(show_uid_input, |row| {
                    row.child(div().w(px(176.0)).child(Input::new(props.uid_input).small()))
                })
                .when(!show_uid_input, |row| {
                    row.child(
                        div()
                            .id("mine-uid-chip")
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .border_1()
                            .border_color(p.line)
                            .cursor_pointer()
                            .font_family("JetBrains Mono")
                            .text_size(xs_px)
                            .text_color(p.ink_3)
                            .hover(|s| s.border_color(p.accent).text_color(p.accent))
                            .on_click(move |_, w, cx| {
                                on_toggle_uid(MineAction::ToggleUidEdit, w, cx)
                            })
                            .child(format!("UID {}", props.uid_text)),
                    )
                })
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
                }),
        );

    // 可折叠的回复对象选择面板（默认收起，点击顶部下拉按钮展开）
    let mut target_drawer = h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_1p5()
        .flex_wrap()
        .bg(p.side_bg)
        .border_b_1()
        .border_color(p.line)
        .child(
            div()
                .id("mine-t-all")
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_size(xs_px)
                .cursor_pointer()
                .border_1()
                .border_color(if props.selected_target.is_none() {
                    p.accent
                } else {
                    p.line
                })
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

    for t in props.targets.iter().take(24) {
        let active = props.selected_target == Some(t.user.as_str());
        let name = t.user.clone();
        let on_t = on_action.clone();
        target_drawer = target_drawer.child(
            div()
                .id(SharedString::from(format!("mine-t-{}", t.user)))
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_size(xs_px)
                .cursor_pointer()
                .border_1()
                .border_color(if active { p.accent } else { p.line })
                .bg(if active { p.accent_soft } else { p.card })
                .text_color(if active { p.accent } else { p.ink_2 })
                .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
                .on_click(move |_, w, cx| {
                    on_t(MineAction::SelectTarget(Some(name.clone())), w, cx)
                })
                .child(format!("{} ({})", t.user, t.count)),
        );
    }

    // 同步状态条（仅运行中或报错时显示）
    let status_banner = if sync_running {
        Some((
            true,
            false,
            format!(
                "同步中：{}（第 {} 页，新增 {} 条）",
                props.sync_state.text, props.sync_state.page, props.sync_state.added
            ),
        ))
    } else if !props.sync_state.error.is_empty() {
        Some((false, true, format!("同步失败：{}", props.sync_state.error)))
    } else {
        None
    };

    // 确定当前右侧检视器选中的评论（默认选中第一条）
    let active_item = props
        .selected_key
        .and_then(|k| props.items.iter().find(|it| it.key == k))
        .or_else(|| props.items.first());
    let active_key = active_item.map(|it| it.key.as_str());

    // 2. 左侧高密度按日分组列表
    let mut left_list = v_flex().w_full();
    if props.items.is_empty() {
        left_list = left_list.child(
            div()
                .py_12()
                .px_4()
                .text_center()
                .text_size(sub_px)
                .text_color(p.ink_3)
                .child("暂无评论记录，填入 UID 后点击「同步最新」"),
        );
    } else {
        let mut last_day: Option<&str> = None;
        for it in props.items {
            let day = if it.time.len() >= 10 {
                &it.time[..10]
            } else {
                ""
            };
            if !day.is_empty() && last_day != Some(day) {
                last_day = Some(day);
                let wd = weekday_of(day);
                let day_cnt = props
                    .items
                    .iter()
                    .filter(|x| x.time.starts_with(day))
                    .count();
                left_list = left_list.child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .justify_between()
                        .bg(p.side_bg)
                        .border_b_1()
                        .border_color(p.line)
                        .font_family("JetBrains Mono")
                        .text_size(xs_px)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink_3)
                        .child(format!("{day} {wd}"))
                        .child(format!("{day_cnt} 条")),
                );
            }

            let is_sel = active_key == Some(it.key.as_str());
            let item_key = it.key.clone();
            let on_sel = on_action.clone();
            let time_hms = if it.time.len() >= 19 {
                &it.time[11..19]
            } else {
                it.time.as_str()
            };
            let preview = truncate_chars(&strip_html_tags(&it.content), 64);
            let sub_line = if !it.to_user.is_empty() && !it.post_title.is_empty() {
                format!("回复 @{} · 《{}》", it.to_user, truncate_chars(&it.post_title, 26))
            } else if !it.post_title.is_empty() {
                format!("《{}》", truncate_chars(&it.post_title, 34))
            } else if !it.to_user.is_empty() {
                format!("回复 @{}", it.to_user)
            } else {
                String::new()
            };

            left_list = left_list.child(
                v_flex()
                    .id(SharedString::from(format!("mine-row-{}", it.key)))
                    .w_full()
                    .px_4()
                    .py_3()
                    .gap_1()
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(p.line)
                    .border_l_2()
                    .border_color(if is_sel { p.accent } else { transparent_black() })
                    .bg(if is_sel { p.accent_soft } else { p.card })
                    .hover(|s| s.bg(if is_sel { p.accent_soft } else { p.card_hover }))
                    .on_click(move |_, w, cx| {
                        on_sel(MineAction::SelectItem(item_key.clone()), w, cx)
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(xs_px)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if it.bar.is_empty() { p.ink_3 } else { p.accent })
                                    .child(if it.bar.is_empty() {
                                        "股吧评论".to_string()
                                    } else {
                                        it.bar.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .font_family("JetBrains Mono")
                                    .text_size(xs_px)
                                    .text_color(p.ink_3)
                                    .child(time_hms.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(quote_px)
                            .text_color(p.ink)
                            .child(if preview.is_empty() {
                                "(无正文)".to_string()
                            } else {
                                preview
                            }),
                    )
                    .when(!sub_line.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .text_size(xs_px)
                                .text_color(p.ink_3)
                                .child(sub_line),
                        )
                    }),
            );
        }

        if props.has_more {
            left_list = left_list.child(
                div().py_3().flex().justify_center().child(
                    Button::new("mine-load-more")
                        .secondary()
                        .small()
                        .label(if props.loading_more {
                            "加载中…"
                        } else {
                            "加载更早评论"
                        })
                        .on_click(move |_, w, cx| on_more(MineAction::LoadMore, w, cx)),
                ),
            );
        }
    }

    // 3. 右侧对话上下文检视器
    let detail_pane: AnyElement = if let Some(it) = active_item {
        let copy_txt = strip_html_tags(&it.content);
        let link = it.link.clone();
        let on_c = on_action.clone();
        let on_l = on_action.clone();
        let clean_quote = strip_html_tags(&it.to_text);
        let clean_body = strip_html_tags(&it.content);
        let sync_foot = props
            .meta
            .filter(|m| !m.last_sync.is_empty())
            .map(|m| format!("上次同步 {}", m.last_sync))
            .unwrap_or_default();

        div()
            .id("mine-detail-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(740.0))
                    .mx_auto()
                    .p_6()
                    .gap_5()
                    .rounded_xl()
                    .bg(p.card)
                    .border_1()
                    .border_color(p.line)
                    // 原帖标题头 + 操作按钮
                    .child(
                        h_flex()
                            .w_full()
                            .pb_4()
                            .gap_4()
                            .items_start()
                            .justify_between()
                            .border_b_1()
                            .border_color(p.line)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .when(!it.bar.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_size(sub_px)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.accent)
                                                .child(it.bar.clone()),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(title_px)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.ink)
                                            .child(if it.post_title.is_empty() {
                                                "原帖内容".to_string()
                                            } else {
                                                format!("《{}》", it.post_title)
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .child(
                                        Button::new("mine-detail-copy")
                                            .secondary()
                                            .small()
                                            .label("复制")
                                            .on_click(move |_, w, cx| {
                                                on_c(MineAction::CopyText(copy_txt.clone()), w, cx)
                                            }),
                                    )
                                    .when(!link.is_empty(), |row| {
                                        let l = link.clone();
                                        row.child(
                                            Button::new("mine-detail-link")
                                                .secondary()
                                                .small()
                                                .label("原文 ↗")
                                                .on_click(move |_, w, cx| {
                                                    on_l(MineAction::OpenLink(l.clone()), w, cx)
                                                }),
                                        )
                                    }),
                            ),
                    )
                    // 对话线程：被回复的原话在上，我的评论在下
                    .child(
                        v_flex()
                            .w_full()
                            .gap_3()
                            .when(!clean_quote.is_empty() || !it.to_user.is_empty(), |col| {
                                let to_u = it.to_user.clone();
                                let on_filter_u = on_action.clone();
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .p_3p5()
                                        .gap_1p5()
                                        .rounded_lg()
                                        .bg(p.side_bg)
                                        .border_l_3()
                                        .border_color(p.line_strong)
                                        .when(!it.to_user.is_empty(), |q| {
                                            q.child(
                                                div()
                                                    .id("mine-detail-quote-user")
                                                    .cursor_pointer()
                                                    .text_size(sub_px)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.ink_2)
                                                    .hover(|s| s.text_color(p.accent))
                                                    .on_click(move |_, w, cx| {
                                                        on_filter_u(
                                                            MineAction::SelectTarget(Some(
                                                                to_u.clone(),
                                                            )),
                                                            w,
                                                            cx,
                                                        )
                                                    })
                                                    .child(format!("@{}", it.to_user)),
                                            )
                                        })
                                        .when(!clean_quote.is_empty(), |q| {
                                            q.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(quote_px)
                                                    .text_color(p.ink_2)
                                                    .child(
                                                        TextView::markdown(
                                                            SharedString::from(format!(
                                                                "mine-dq-{}",
                                                                it.key
                                                            )),
                                                            clean_quote,
                                                        )
                                                        .selectable(true),
                                                    ),
                                            )
                                        }),
                                )
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .p_4()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(p.accent_soft)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(sub_px)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.accent)
                                                    .child("我的评论"),
                                            )
                                            .child(
                                                div()
                                                    .font_family("JetBrains Mono")
                                                    .text_size(xs_px)
                                                    .text_color(p.ink_3)
                                                    .child(it.time.clone()),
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
                                                    SharedString::from(format!(
                                                        "mine-db-{}",
                                                        it.key
                                                    )),
                                                    if clean_body.is_empty() {
                                                        "(无正文)".to_string()
                                                    } else {
                                                        clean_body
                                                    },
                                                )
                                                .selectable(true),
                                            ),
                                    ),
                            ),
                    )
                    // 底部元信息
                    .child(
                        h_flex()
                            .w_full()
                            .pt_3()
                            .border_t_1()
                            .border_color(p.line)
                            .justify_between()
                            .text_size(xs_px)
                            .text_color(p.ink_3)
                            .child(if !it.to_user.is_empty() {
                                format!("回复对象：{}", it.to_user)
                            } else if !it.post_user.is_empty() {
                                format!("帖主：{}", it.post_user)
                            } else {
                                "直接评论".to_string()
                            })
                            .child(sync_foot),
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(sub_px)
            .text_color(p.ink_3)
            .child("选择左侧一条评论查看上下文")
            .into_any_element()
    };

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(p.bg)
        .child(toolbar)
        .when(props.target_picker_open && !props.targets.is_empty(), |el| {
            el.child(target_drawer)
        })
        .when_some(status_banner, |el, (running, is_err, txt)| {
            el.child(
                div()
                    .w_full()
                    .px_4()
                    .py_1()
                    .bg(if running { p.accent_soft } else { p.chrome })
                    .border_b_1()
                    .border_color(p.line)
                    .text_size(xs_px)
                    .text_color(if is_err {
                        p.danger
                    } else if running {
                        p.accent
                    } else {
                        p.ink_3
                    })
                    .child(txt),
            )
        })
        .child(
            h_flex()
                .flex_1()
                .w_full()
                .min_h_0()
                .child(
                    div()
                        .id("mine-master-scroll")
                        .w(px(430.0))
                        .flex_shrink_0()
                        .h_full()
                        .bg(p.card)
                        .border_r_1()
                        .border_color(p.line)
                        .overflow_y_scrollbar()
                        .child(left_list),
                )
                .child(detail_pane),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn test_strip_html_tags_anchor() {
        let raw = r#"<a href="http://iguba.eastmoney.com/3381017724238940">@美味的姐</a> 我今天七个票全红[可怜]"#;
        assert_eq!(strip_html_tags(raw), "@美味的姐 我今天七个票全红[可怜]");
    }
}
