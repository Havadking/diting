//! 方案 D 圆角大盘行情卡（三大指数 + 沪深300 + 两市成交额与放缩量 + KOSPI + 时钟与快捷收起）。

use diting_core::models::MarketPayload;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;

fn phase_label(phase: &str) -> &'static str {
    match phase {
        "pre" | "pre_open" => "集合竞价",
        "open" | "trading" => "盘中",
        "lunch" => "午间休市",
        "closed" => "已收盘",
        "holiday" => "休市",
        _ => "",
    }
}

fn format_amt_yuan(amt_yuan: f64) -> String {
    if amt_yuan >= 1e12 {
        format!("{:.2}万亿", amt_yuan / 1e12)
    } else if amt_yuan > 0.0 {
        format!("{:.0}亿", amt_yuan / 1e8)
    } else {
        "—".to_string()
    }
}

fn format_diff_yuan(diff_yuan: i64) -> String {
    let yi = (diff_yuan.abs() as f64 / 1e8).round() as i64;
    if diff_yuan > 0 {
        format!("+{yi}亿")
    } else if diff_yuan < 0 {
        format!("−{yi}亿")
    } else {
        "持平".to_string()
    }
}

fn seg_box(p: &DitingPalette) -> Div {
    h_flex()
        .h_full()
        .px(px(12.0))
        .gap(px(10.0))
        .items_center()
        .border_r_1()
        .border_color(p.line)
        .flex_shrink_0()
}

pub fn render_market_strip(
    market: Option<&MarketPayload>,
    p: &DitingPalette,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let close_btn = div()
        .id("mkt-hide-btn")
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .tooltip(|w, cx| Tooltip::new("收起大盘条（顶栏走势图标可恢复）").build(w, cx))
        .on_click(move |_, w, cx| on_hide(w, cx))
        .child(
            svg()
                .path(IconName::X.path())
                .size(px(12.0))
                .text_color(p.ink_3),
        );

    let wrap_card = |inner: Div| -> AnyElement {
        div()
            .w_full()
            .px(px(10.0))
            .pb(px(8.0))
            .bg(p.canvas)
            .flex_shrink_0()
            .child(inner)
            .into_any_element()
    };

    let base_card = || {
        h_flex()
            .w_full()
            .h(px(32.0))
            .items_center()
            .rounded(px(10.0))
            .bg(p.card)
            .border_1()
            .border_color(p.line)
            .shadow_xs()
            .text_xs()
            .overflow_x_hidden()
    };

    let Some(m) = market else {
        return wrap_card(
            base_card()
                .px(px(14.0))
                .justify_between()
                .child(div().text_color(p.ink_3).child("大盘行情加载中…"))
                .child(close_btn),
        );
    };

    if let Some(err) = &m.err {
        if m.idx.is_empty() {
            return wrap_card(
                base_card()
                    .px(px(14.0))
                    .justify_between()
                    .child(
                        div()
                            .text_color(p.ink_3)
                            .child(format!("大盘行情暂不可用：{err}")),
                    )
                    .child(close_btn),
            );
        }
    }

    let is_live = m.phase == "open" || m.phase == "trading";
    let is_stale = !is_live && m.phase != "pre" && m.phase != "pre_open";

    let mut card = base_card();

    // 1. 交易阶段圆点 + 文本
    let phase = phase_label(&m.phase);
    if !phase.is_empty() {
        let dot_color = if is_live {
            p.stock_red
        } else if m.phase == "pre" || m.phase == "pre_open" {
            p.warn
        } else {
            p.ink_3
        };
        card = card.child(
            seg_box(p)
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_live { p.stock_red } else { p.ink_3 })
                        .child(phase),
                ),
        );
    }

    // 2. 指数区（红涨绿跌）
    if !m.idx.is_empty() {
        let mut idx_seg = seg_box(p).gap(px(12.0));
        for idx in &m.idx {
            let color = if idx.chg > 0.0 {
                p.stock_red
            } else if idx.chg < 0.0 {
                p.ok
            } else {
                p.ink_2
            };
            let sign = if idx.chg > 0.0 { "+" } else { "" };
            idx_seg = idx_seg.child(
                h_flex()
                    .gap(px(5.0))
                    .items_baseline()
                    .when(is_stale, |el| el.opacity(0.76))
                    .child(div().text_color(p.ink_3).child(idx.nm.clone()))
                    .child(
                        div()
                            .font_family("JetBrains Mono")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(format!("{:.2}", idx.px)),
                    )
                    .child(
                        div()
                            .font_family("JetBrains Mono")
                            .text_color(color)
                            .child(format!("{sign}{:.2}%", idx.chg)),
                    ),
            );
        }
        card = card.child(idx_seg);
    }

    // 3. 两市成交额 + 放量/缩量徽标
    if m.amt > 0.0 {
        let mut amt_seg = seg_box(p)
            .gap(px(7.0))
            .child(div().text_color(p.ink_3).child("两市"))
            .child(
                div()
                    .font_family("JetBrains Mono")
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child(format_amt_yuan(m.amt)),
            );

        if let Some(vol) = &m.vol {
            let (tag_label, tag_bg, tag_fg) = match vol.tag.as_str() {
                "more" => ("放量", p.stock_red_soft, p.stock_red),
                "less" => ("缩量", p.ok_soft, p.ok),
                _ => ("平量", p.hover, p.ink_2),
            };
            let diff_str = format_diff_yuan(vol.diff);
            let pct_sign = if vol.ratio > 0.0 { "+" } else { "" };
            let pct_str = format!("{pct_sign}{:.1}%", vol.ratio * 100.0);
            amt_seg = amt_seg
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(tag_bg)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tag_fg)
                        .child(tag_label),
                )
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_color(p.ink_2)
                        .child(format!("{diff_str} ({pct_str})")),
                );
        }
        card = card.child(amt_seg);
    }

    // 4. 韩国 KOSPI
    if let Some(kospi) = &m.kospi {
        let k_color = if kospi.chg > 0.0 {
            p.stock_red
        } else if kospi.chg < 0.0 {
            p.ok
        } else {
            p.ink_2
        };
        let sign = if kospi.chg > 0.0 { "+" } else { "" };
        card = card.child(
            seg_box(p)
                .gap(px(5.0))
                .child(div().text_color(p.ink_3).child("KOSPI"))
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(k_color)
                        .child(format!("{sign}{:.2}%", kospi.chg)),
                ),
        );
    }

    // 5. 右侧时间戳 + 快捷收起按钮
    card = card.child(
        h_flex()
            .ml_auto()
            .px(px(10.0))
            .gap(px(8.0))
            .items_center()
            .flex_shrink_0()
            .when(!m.at.is_empty(), |el| {
                el.child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_color(p.ink_3)
                        .child(m.at.clone()),
                )
            })
            .child(close_btn),
    );

    wrap_card(card)
}
