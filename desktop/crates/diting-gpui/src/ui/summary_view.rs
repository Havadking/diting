//! AI 日报视图（方案二 · 盘后复盘看板：单行横向博主切换 + 核心结论卡 + 个股台账/板块脉络双栏分屏 + 原文切换）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use diting_core::db::summaries::SummaryRecord;
use diting_core::models::UserConfig;
use gpui_kit::component::button::*;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{body_font_px, parse_hex_color, ui_scale, DitingPalette};
use crate::utils::content::weekday_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LedgerFilter {
    #[default]
    All,
    Hold,
    BuyAdd,
    SellReduce,
    Watch,
}

impl LedgerFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Hold => "持有 / 做T",
            Self::BuyAdd => "买入 / 加仓",
            Self::SellReduce => "卖出 / 减仓",
            Self::Watch => "观察 / 其它",
        }
    }
}

pub enum SummaryAction {
    PrevDay,
    NextDay,
    Today,
    SelectUser(String),
    Generate { force: bool },
    CopyMarkdown(String),
    OpenAiSettings,
    SetLedgerFilter(LedgerFilter),
    ToggleRawMode(bool),
}

pub struct SummaryViewProps<'a> {
    pub date: &'a str,
    pub selected_user: Option<&'a str>,
    pub users: &'a [UserConfig],
    pub avatars: &'a HashMap<String, PathBuf>,
    pub done_users: &'a HashSet<String>,
    pub current_count: usize,
    pub summary: Option<&'a SummaryRecord>,
    pub busy: bool,
    pub error: Option<&'a str>,
    pub ledger_filter: LedgerFilter,
    pub raw_mode: bool,
    pub zoom_pct: u16,
    pub ui_font_size: u16,
    pub body_font_size: u16,
    pub palette: &'a DitingPalette,
}

// ---------- Markdown 结构化解析（兼容默认 6 段模板，异常格式自动回退纯 Markdown） ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    Hold,
    BuyAdd,
    SellReduce,
    Watch,
}

#[derive(Debug, Clone)]
struct StockRow {
    name: String,
    code: String,
    action: String,
    action_sub: String,
    kind: ActionKind,
    condition: String,
    evidence: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
struct SectorPoint {
    title: String,
    body: String,
}

#[derive(Debug, Clone)]
struct ExtraSection {
    title: String,
    markdown: String,
}

#[derive(Debug, Default)]
struct ParsedSummary {
    stance: Option<String>,
    overview: String,
    sectors: Vec<SectorPoint>,
    stocks: Vec<StockRow>,
    extras: Vec<ExtraSection>,
}

impl ParsedSummary {
    fn is_structured(&self) -> bool {
        !self.overview.is_empty() || !self.sectors.is_empty() || !self.stocks.is_empty()
    }
}

fn strip_md_inline(s: &str) -> String {
    s.replace("**", "").replace("__", "").trim().to_string()
}

fn classify_action(act: &str) -> ActionKind {
    if act.contains("卖") || act.contains("减仓") || act.contains("止盈") || act.contains("清仓") || act.contains("跑") {
        if act.contains("持有") && !act.contains("清仓") {
            ActionKind::Hold
        } else {
            ActionKind::SellReduce
        }
    } else if act.contains("买") || act.contains("加仓") || act.contains("开仓") || act.contains("建仓") || act.contains("低吸") {
        ActionKind::BuyAdd
    } else if act.contains("持有") || act.contains("做T") || act.contains("做t") || act.contains("拿") {
        ActionKind::Hold
    } else {
        ActionKind::Watch
    }
}

fn split_stock_name_code(raw: &str) -> (String, String) {
    let clean = strip_md_inline(raw);
    for (open, close) in [('(', ')'), ('（', '）')] {
        if let Some(i) = clean.find(open) {
            if let Some(j) = clean[i..].find(close) {
                let name = clean[..i].trim().to_string();
                let code = clean[i + open.len_utf8()..i + j].trim().to_string();
                if !name.is_empty() {
                    return (name, code);
                }
            }
        }
    }
    (clean, String::new())
}

fn split_action_main_sub(raw: &str) -> (String, String) {
    let clean = strip_md_inline(raw);
    for (open, close) in [('(', ')'), ('（', '）')] {
        if let Some(i) = clean.find(open) {
            if let Some(j) = clean[i..].find(close) {
                let main = clean[..i].trim().to_string();
                let sub = clean[i + open.len_utf8()..i + j].trim().to_string();
                if !main.is_empty() {
                    return (main, sub);
                }
            }
        }
    }
    (clean, String::new())
}

fn split_evidence_items(raw: &str) -> Vec<(String, String)> {
    let clean = strip_md_inline(raw);
    if clean.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = clean
        .split([';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let mut time = String::new();
        let mut body = part;
        for (open, close) in [('(', ')'), ('（', '）')] {
            if let Some(rest) = part.strip_prefix(open) {
                if let Some(end) = rest.find(close) {
                    let cand = rest[..end].trim();
                    if cand.len() >= 4 && cand.len() <= 8 && cand.contains(':') {
                        time = cand.to_string();
                        body = rest[end + close.len_utf8()..].trim();
                        break;
                    }
                }
            }
        }
        out.push((time, body.to_string()));
    }
    out
}

fn extract_stance(overview: &str) -> (Option<String>, String) {
    let clean = strip_md_inline(overview);
    for kw in ["偏多", "看多", "偏空", "看空", "观望", "谨慎", "中性"] {
        if let Some(rest) = clean.strip_prefix(kw) {
            let trimmed = rest.trim_start_matches(['。', '，', ',', '：', ':', ' ']);
            return (
                Some(kw.to_string()),
                if trimmed.is_empty() {
                    clean.clone()
                } else {
                    trimmed.to_string()
                },
            );
        }
    }
    for kw in ["偏多", "偏空", "观望", "中性"] {
        if clean.contains(kw) {
            return (Some(kw.to_string()), clean);
        }
    }
    (None, clean)
}

fn parse_summary_markdown(md: &str) -> ParsedSummary {
    let mut parsed = ParsedSummary::default();
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur_title = String::new();
    let mut cur_lines: Vec<String> = Vec::new();

    for line in md.lines() {
        let trimmed = line.trim();
        if let Some(h) = trimmed.strip_prefix("## ") {
            if !cur_title.is_empty() || !cur_lines.is_empty() {
                sections.push((std::mem::take(&mut cur_title), std::mem::take(&mut cur_lines)));
            }
            cur_title = strip_md_inline(h);
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            if !cur_title.is_empty() || !cur_lines.is_empty() {
                sections.push((std::mem::take(&mut cur_title), std::mem::take(&mut cur_lines)));
            }
            cur_title = strip_md_inline(h);
        } else if trimmed.starts_with("# ") {
            // 顶级标题（如 `# 女大炒股暴富 · 2026-12-25 动态整理`）已在顶部标题卡展示
            continue;
        } else {
            cur_lines.push(line.to_string());
        }
    }
    if !cur_title.is_empty() || !cur_lines.is_empty() {
        sections.push((cur_title, cur_lines));
    }

    for (title, lines) in sections {
        let body = lines.join("\n").trim().to_string();
        if body.is_empty() {
            continue;
        }
        if title.contains("总览") || title.contains("一句话") {
            let (stance, text) = extract_stance(&body);
            parsed.stance = stance;
            parsed.overview = text;
        } else if title.contains("板块") || title.contains("大盘") {
            for l in &lines {
                let t = l.trim();
                let item = t
                    .strip_prefix("- ")
                    .or_else(|| t.strip_prefix("* "))
                    .or_else(|| t.strip_prefix("• "))
                    .unwrap_or(t)
                    .trim();
                if item.is_empty() {
                    continue;
                }
                let clean = strip_md_inline(item);
                if let Some(pos) = clean.find('：').or_else(|| clean.find(':')) {
                    let head = clean[..pos].trim();
                    let rest = clean[pos + if clean[pos..].starts_with('：') { '：'.len_utf8() } else { 1 }..].trim();
                    if !head.is_empty() && head.chars().count() <= 14 && !rest.is_empty() {
                        parsed.sectors.push(SectorPoint {
                            title: head.to_string(),
                            body: rest.to_string(),
                        });
                        continue;
                    }
                }
                parsed.sectors.push(SectorPoint {
                    title: "补充".to_string(),
                    body: clean,
                });
            }
        } else if title.contains("台账") || title.contains("个股操作") {
            let mut row_idx = 0usize;
            for l in &lines {
                let t = l.trim();
                if !t.starts_with('|') {
                    continue;
                }
                let cells: Vec<&str> = t
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .collect();
                if cells.len() < 2 {
                    continue;
                }
                // 跳过表头和分隔线
                if cells.iter().all(|c| c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')) {
                    continue;
                }
                if row_idx == 0 && (cells[0].contains("股票") || cells[0].contains("标的")) {
                    row_idx += 1;
                    continue;
                }
                row_idx += 1;
                let (name, code) = split_stock_name_code(cells[0]);
                let raw_action = strip_md_inline(cells.get(1).copied().unwrap_or(""));
                let kind = classify_action(&raw_action);
                let (action, action_sub) = split_action_main_sub(&raw_action);
                let condition = strip_md_inline(cells.get(2).copied().unwrap_or("未提及"));
                let evidence = split_evidence_items(cells.get(3).copied().unwrap_or(""));
                parsed.stocks.push(StockRow {
                    name,
                    code,
                    action,
                    action_sub,
                    kind,
                    condition,
                    evidence,
                });
            }
            if parsed.stocks.is_empty() {
                parsed.extras.push(ExtraSection {
                    title,
                    markdown: body,
                });
            }
        } else {
            let clean_title = title
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '、' || c == ' ')
                .to_string();
            parsed.extras.push(ExtraSection {
                title: if clean_title.is_empty() { "补充说明".to_string() } else { clean_title },
                markdown: body,
            });
        }
    }

    parsed
}

fn stance_colors(stance: &str, p: &DitingPalette) -> (Hsla, Hsla) {
    if stance.contains("多") {
        (p.stock_red, p.stock_red_soft)
    } else if stance.contains("空") {
        (p.ok, p.k_post_bg)
    } else {
        (p.warn, p.warn_soft)
    }
}

fn action_colors(kind: ActionKind, p: &DitingPalette) -> (Hsla, Hsla) {
    match kind {
        ActionKind::Hold => (p.stock_red, p.stock_red_soft),
        ActionKind::BuyAdd => (p.accent, p.accent_soft),
        ActionKind::SellReduce => (p.ok, p.k_post_bg),
        ActionKind::Watch => (p.ink_2, p.hover),
    }
}

pub fn render_summary_view(
    props: SummaryViewProps<'_>,
    on_action: impl Fn(SummaryAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let scale = ui_scale(props.zoom_pct, props.ui_font_size);
    let body_raw = body_font_px(props.zoom_pct, props.body_font_size);
    let body_px = px(body_raw);
    let body_sub_px = px((body_raw - 1.0).max(11.5));
    let sub_px = px(12.5 * scale);
    let xs_px = px(11.5 * scale);

    let on_prev = on_action.clone();
    let on_next = on_action.clone();
    let on_today = on_action.clone();
    let on_gen = on_action.clone();
    let on_regen = on_action.clone();
    let on_copy = on_action.clone();
    let on_ai_cfg = on_action.clone();
    let on_mode_board = on_action.clone();
    let on_mode_raw = on_action.clone();

    let wd = weekday_of(props.date);

    // 1. 顶部控制条（日期 + 操作）+ 全宽单行横向滚动博主条（高缩放下不挤压）
    let top_toolbar = h_flex()
        .w_full()
        .px_4()
        .py_2()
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
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .p_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(p.line)
                        .bg(p.bg)
                        .child(
                            div()
                                .id("sum-prev-day")
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(p.ink_2)
                                .hover(|s| s.bg(p.card).text_color(p.ink))
                                .on_click(move |_, w, cx| {
                                    on_prev(SummaryAction::PrevDay, w, cx)
                                })
                                .child("‹"),
                        )
                        .child(
                            div()
                                .px_2()
                                .font_family("JetBrains Mono")
                                .text_size(sub_px)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink)
                                .child(format!("{} {wd}", props.date)),
                        )
                        .child(
                            div()
                                .id("sum-next-day")
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(p.ink_2)
                                .hover(|s| s.bg(p.card).text_color(p.ink))
                                .on_click(move |_, w, cx| {
                                    on_next(SummaryAction::NextDay, w, cx)
                                })
                                .child("›"),
                        ),
                )
                .child(
                    Button::new("sum-today")
                        .ghost()
                        .small()
                        .label("今天")
                        .on_click(move |_, w, cx| on_today(SummaryAction::Today, w, cx)),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_1p5()
                .items_center()
                .when_some(props.summary, |row, rec| {
                    let text = rec.text.clone();
                    row.child(
                        h_flex()
                            .p_0p5()
                            .rounded_md()
                            .bg(p.bg)
                            .border_1()
                            .border_color(p.line)
                            .child(
                                div()
                                    .id("sum-mode-board")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_size(xs_px)
                                    .cursor_pointer()
                                    .bg(if !props.raw_mode { p.card } else { transparent_black() })
                                    .text_color(if !props.raw_mode { p.ink } else { p.ink_3 })
                                    .font_weight(if !props.raw_mode {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .on_click(move |_, w, cx| {
                                        on_mode_board(SummaryAction::ToggleRawMode(false), w, cx)
                                    })
                                    .child("看板"),
                            )
                            .child(
                                div()
                                    .id("sum-mode-raw")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_size(xs_px)
                                    .cursor_pointer()
                                    .bg(if props.raw_mode { p.card } else { transparent_black() })
                                    .text_color(if props.raw_mode { p.ink } else { p.ink_3 })
                                    .font_weight(if props.raw_mode {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .on_click(move |_, w, cx| {
                                        on_mode_raw(SummaryAction::ToggleRawMode(true), w, cx)
                                    })
                                    .child("原文"),
                            ),
                    )
                    .child(
                        Button::new("sum-copy")
                            .secondary()
                            .small()
                            .label("复制 MD")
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

    let mut blogger_strip = h_flex()
        .id("sum-blogger-strip")
        .w_full()
        .h(px(38.0 * scale.clamp(1.0, 1.25)))
        .px_4()
        .items_center()
        .gap_1()
        .bg(p.card)
        .border_b_1()
        .border_color(p.line)
        .overflow_x_scroll();

    for u in props.users {
        let active = props.selected_user == Some(u.name.as_str());
        let done = props.done_users.contains(&u.name);
        let dot = u
            .color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(p.accent);
        let avatar_path = props.avatars.get(&u.source.skey(&u.uid)).cloned();
        let uname = u.name.clone();
        let on_sel = on_action.clone();

        let chip_mark: AnyElement = if let Some(path) = avatar_path {
            div()
                .w(px(18.0))
                .h(px(18.0))
                .rounded_full()
                .overflow_hidden()
                .flex_shrink_0()
                .border_1()
                .border_color(if active { p.accent } else { dot.opacity(0.5) })
                .child(
                    img(path)
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else {
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(dot)
                .into_any_element()
        };

        blogger_strip = blogger_strip.child(
            h_flex()
                .id(SharedString::from(format!("sum-u-{}", u.name)))
                .flex_shrink_0()
                .h_full()
                .px_3()
                .gap_1p5()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if active { p.accent } else { transparent_black() })
                .hover(|s| s.bg(p.hover))
                .on_click(move |_, w, cx| on_sel(SummaryAction::SelectUser(uname.clone()), w, cx))
                .child(chip_mark)
                .child(
                    div()
                        .text_size(sub_px)
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { p.accent } else { p.ink_2 })
                        .child(u.name.clone()),
                )
                .when(done, |el| {
                    el.child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(p.ok))
                }),
        );
    }

    // 2. 主体内容区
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
        let parsed = parse_summary_markdown(&rec.text);
        let use_cockpit = !props.raw_mode && parsed.is_structured();

        if !use_cockpit {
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
                        .max_w(px(960.0))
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
                                .text_size(xs_px)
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
                                        SharedString::from(format!(
                                            "sum-md-{}-{}",
                                            rec.name, rec.date
                                        )),
                                        rec.text.clone(),
                                    )
                                    .selectable(true),
                                ),
                        ),
                )
                .into_any_element()
        } else {
            // 方案二：盘后复盘看板
            let stale = props.current_count > rec.item_count;
            let meta_line = format!(
                "{} · 基于 {} 条动态 · {} 生成{}",
                rec.model,
                rec.item_count,
                rec.created_at,
                if stale {
                    format!(" · 新增 {} 条未汇总", props.current_count - rec.item_count)
                } else {
                    String::new()
                }
            );

            // 顶部核心结论卡
            let thesis_card = h_flex()
                .w_full()
                .p_5()
                .gap_6()
                .items_center()
                .justify_between()
                .rounded_xl()
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2p5()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(px(19.0 * scale))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.ink)
                                        .child(format!("{} · {}", rec.name, rec.date)),
                                )
                                .when_some(parsed.stance.as_deref(), |row, st| {
                                    let (fg, bg) = stance_colors(st, p);
                                    row.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(bg)
                                            .text_size(sub_px)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(fg)
                                            .child(st.to_string()),
                                    )
                                })
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_size(xs_px)
                                        .text_color(if stale { p.warn } else { p.ink_3 })
                                        .child(meta_line),
                                ),
                        )
                        .when(!parsed.overview.is_empty(), |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(body_px)
                                    .text_color(p.ink_2)
                                    .child(
                                        TextView::markdown(
                                            SharedString::from(format!(
                                                "sum-ov-{}-{}",
                                                rec.name, rec.date
                                            )),
                                            parsed.overview.clone(),
                                        )
                                        .selectable(true),
                                    ),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_5()
                        .pl_5()
                        .border_l_1()
                        .border_color(p.line)
                        .child(stat_cell("提及个股", parsed.stocks.len(), p.stock_red, p, scale))
                        .child(stat_cell("板块脉络", parsed.sectors.len(), p.ink, p, scale))
                        .child(stat_cell("当日动态", props.current_count, p.ink, p, scale)),
                );

            // 左侧：个股操作台账面板
            let filtered_stocks: Vec<&StockRow> = parsed
                .stocks
                .iter()
                .filter(|s| match props.ledger_filter {
                    LedgerFilter::All => true,
                    LedgerFilter::Hold => s.kind == ActionKind::Hold,
                    LedgerFilter::BuyAdd => s.kind == ActionKind::BuyAdd,
                    LedgerFilter::SellReduce => s.kind == ActionKind::SellReduce,
                    LedgerFilter::Watch => s.kind == ActionKind::Watch,
                })
                .collect();

            let mut filter_seg = h_flex()
                .gap_0p5()
                .p_0p5()
                .rounded_md()
                .bg(p.bg)
                .border_1()
                .border_color(p.line);
            for f in [
                LedgerFilter::All,
                LedgerFilter::Hold,
                LedgerFilter::BuyAdd,
                LedgerFilter::SellReduce,
                LedgerFilter::Watch,
            ] {
                let on = props.ledger_filter == f;
                let on_f = on_action.clone();
                filter_seg = filter_seg.child(
                    div()
                        .id(SharedString::from(format!("sum-lf-{f:?}")))
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .text_size(xs_px)
                        .cursor_pointer()
                        .bg(if on { p.card } else { transparent_black() })
                        .text_color(if on { p.ink } else { p.ink_3 })
                        .font_weight(if on {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .on_click(move |_, w, cx| {
                            on_f(SummaryAction::SetLedgerFilter(f), w, cx)
                        })
                        .child(f.label()),
                );
            }

            let col_stk_w = px(88.0 * scale);
            let col_act_w = px(108.0 * scale);
            let col_cond_w = px(104.0 * scale);

            let mut ledger_rows = v_flex().w_full();
            // 表头
            ledger_rows = ledger_rows.child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_3()
                    .bg(p.side_bg)
                    .border_b_1()
                    .border_color(p.line)
                    .text_size(xs_px)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink_3)
                    .child(div().w(col_stk_w).flex_shrink_0().child("股票"))
                    .child(div().w(col_act_w).flex_shrink_0().child("动作"))
                    .child(div().w(col_cond_w).flex_shrink_0().child("价位或条件"))
                    .child(div().flex_1().min_w_0().child("原话依据")),
            );

            if filtered_stocks.is_empty() {
                ledger_rows = ledger_rows.child(
                    div()
                        .py_8()
                        .text_center()
                        .text_size(sub_px)
                        .text_color(p.ink_3)
                        .child("该分类下无个股记录"),
                );
            } else {
                for (idx, st) in filtered_stocks.iter().enumerate() {
                    let (act_fg, act_bg) = action_colors(st.kind, p);
                    let mut ev_col = v_flex().flex_1().min_w_0().gap_1();
                    for (tm, tx) in &st.evidence {
                        ev_col = ev_col.child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_start()
                                .when(!tm.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .w(px(42.0))
                                            .flex_shrink_0()
                                            .font_family("JetBrains Mono")
                                            .text_size(xs_px)
                                            .text_color(p.ink_3)
                                            .child(tm.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(body_sub_px)
                                        .text_color(p.ink_2)
                                        .child(tx.clone()),
                                ),
                        );
                    }

                    ledger_rows = ledger_rows.child(
                        h_flex()
                            .id(SharedString::from(format!("sum-stk-{idx}")))
                            .w_full()
                            .px_4()
                            .py_3()
                            .gap_3()
                            .items_start()
                            .when(idx + 1 < filtered_stocks.len(), |r| {
                                r.border_b_1().border_color(p.line)
                            })
                            .hover(|s| s.bg(p.card_hover))
                            .child(
                                v_flex()
                                    .w(col_stk_w)
                                    .flex_shrink_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(sub_px)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.ink)
                                            .child(st.name.clone()),
                                    )
                                    .when(!st.code.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .font_family("JetBrains Mono")
                                                .text_size(xs_px)
                                                .text_color(p.ink_3)
                                                .child(st.code.clone()),
                                        )
                                    }),
                            )
                            .child(
                                v_flex()
                                    .w(col_act_w)
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .gap_1()
                                    .items_start()
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(act_bg)
                                            .text_size(xs_px)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(act_fg)
                                            .child(st.action.clone()),
                                    )
                                    .when(!st.action_sub.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .w_full()
                                                .text_size(xs_px)
                                                .text_color(p.ink_3)
                                                .child(st.action_sub.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w(col_cond_w)
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .text_size(sub_px)
                                    .text_color(p.ink_2)
                                    .child(st.condition.clone()),
                            )
                            .child(ev_col),
                    );
                }
            }

            let ledger_panel = v_flex()
                .flex_1()
                .min_w(px(520.0))
                .rounded_xl()
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_3()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .border_b_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .text_size(px(15.0 * scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink)
                                .child("个股操作台账"),
                        )
                        .child(filter_seg),
                )
                .child(ledger_rows);

            // 右侧：大盘与板块脉络
            let mut sector_col = v_flex().w_full().px_4().py_1();
            if parsed.sectors.is_empty() {
                sector_col = sector_col.child(
                    div()
                        .py_6()
                        .text_size(sub_px)
                        .text_color(p.ink_3)
                        .child("未提及大盘与板块观点"),
                );
            } else {
                for (idx, sec) in parsed.sectors.iter().enumerate() {
                    sector_col = sector_col.child(
                        v_flex()
                            .w_full()
                            .py_3()
                            .gap_1()
                            .when(idx + 1 < parsed.sectors.len(), |c| {
                                c.border_b_1().border_color(p.line)
                            })
                            .child(
                                div()
                                    .text_size(body_px)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.ink)
                                    .child(sec.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(body_sub_px)
                                    .text_color(p.ink_2)
                                    .child(sec.body.clone()),
                            ),
                    );
                }
            }

            let sector_panel = v_flex()
                .w(px(340.0))
                .flex_shrink_0()
                .rounded_xl()
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(p.line)
                        .text_size(px(15.0 * scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child("大盘与板块脉络"),
                )
                .child(sector_col);

            // 底部补充章节（粉丝问答 / 明日计划 / 其它）
            let mut extras_grid = h_flex().w_full().gap_4().items_start().flex_wrap();
            for (idx, ex) in parsed.extras.iter().enumerate() {
                extras_grid = extras_grid.child(
                    v_flex()
                        .flex_1()
                        .min_w(px(320.0))
                        .rounded_xl()
                        .bg(p.card)
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        .child(
                            div()
                                .w_full()
                                .px_4()
                                .py_2p5()
                                .border_b_1()
                                .border_color(p.line)
                                .text_size(body_px)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink)
                                .child(ex.title.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p_4()
                                .text_size(body_sub_px)
                                .text_color(p.ink_2)
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!(
                                            "sum-ex-{}-{}-{}",
                                            rec.name, rec.date, idx
                                        )),
                                        ex.markdown.clone(),
                                    )
                                    .selectable(true),
                                ),
                        ),
                );
            }

            div()
                .id("summary-cockpit-scroll")
                .flex_1()
                .w_full()
                .overflow_y_scrollbar()
                .p_5()
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(1380.0))
                        .mx_auto()
                        .gap_4()
                        .child(thesis_card)
                        .child(
                            h_flex()
                                .w_full()
                                .gap_4()
                                .items_start()
                                .child(ledger_panel)
                                .child(sector_panel),
                        )
                        .when(!parsed.extras.is_empty(), |col| col.child(extras_grid)),
                )
                .into_any_element()
        }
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
        .child(top_toolbar)
        .child(blogger_strip)
        .child(content)
        .into_any_element()
}

fn stat_cell(
    label: &str,
    val: usize,
    val_color: Hsla,
    p: &DitingPalette,
    scale: f32,
) -> AnyElement {
    v_flex()
        .items_end()
        .gap_0p5()
        .child(
            div()
                .font_family("JetBrains Mono")
                .text_size(px(20.0 * scale))
                .font_weight(FontWeight::BOLD)
                .text_color(val_color)
                .child(val.to_string()),
        )
        .child(
            div()
                .text_size(px(11.5 * scale))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn test_parse_summary_markdown_standard() {
        let sample = r#"# 女大炒股暴富 · 2026-12-25 动态整理

## 1. 一句话总览
**偏多**。主要看多电池链（蔚蓝锂芯、紫竹高科、维科技术）。

## 2. 大盘与板块观点
- **电池板块**：受维科技术上板带动（13:28）。
- **稀土**：提醒别追高（11:06）。

## 3. 个股操作台账
| 股票 | 动作 | 价位或条件 | 依据（时间 + 原话摘要） |
| --- | --- | --- | --- |
| 海欣食品 (002702) | 持有（可部分减仓止盈） | 开板先跑 | (09:34)“海欣食品终于终于”；(14:48)“开板先跑” |
| 北部湾港 (000582) | 加仓 | 下午加仓 | (13:09)“点火！” |
"#;
        let parsed = parse_summary_markdown(sample);
        assert_eq!(parsed.stance.as_deref(), Some("偏多"));
        assert_eq!(parsed.sectors.len(), 2);
        assert_eq!(parsed.stocks.len(), 2);
        assert_eq!(parsed.stocks[0].name, "海欣食品");
        assert_eq!(parsed.stocks[0].code, "002702");
        assert_eq!(parsed.stocks[0].kind, ActionKind::Hold);
        assert_eq!(parsed.stocks[0].evidence.len(), 2);
        assert_eq!(parsed.stocks[0].evidence[0].0, "09:34");
        assert_eq!(parsed.stocks[1].kind, ActionKind::BuyAdd);
    }
}
