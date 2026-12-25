//! 顶部大盘条（三大指数 + 两市成交额 + 相对昨日同时段放量/缩量 + 韩国 KOSPI）。

use diting_core::models::MarketPayload;
use gpui_kit::component::*;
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

pub fn render_market_strip(market: Option<&MarketPayload>, p: &DitingPalette) -> AnyElement {
    let mut row = h_flex()
        .w_full()
        .px_3()
        .py_1()
        .gap_4()
        .items_center()
        .bg(p.chrome)
        .border_b_1()
        .border_color(p.line)
        .text_xs()
        .overflow_x_hidden();

    let Some(m) = market else {
        return row
            .child(div().text_color(p.ink_3).child("大盘行情加载中…"))
            .into_any_element();
    };

    if let Some(err) = &m.err {
        if m.idx.is_empty() {
            return row
                .child(div().text_color(p.ink_3).child(format!("大盘行情暂不可用：{err}")))
                .into_any_element();
        }
    }

    // 交易阶段角标
    let phase = phase_label(&m.phase);
    if !phase.is_empty() {
        let is_live = m.phase == "open" || m.phase == "trading";
        row = row.child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .text_xs()
                .bg(if is_live { p.stock_red_soft } else { p.hover })
                .text_color(if is_live { p.stock_red } else { p.ink_3 })
                .child(phase),
        );
    }

    // 三大指数（A 股红涨绿跌）
    for idx in &m.idx {
        let color = if idx.chg > 0.0 {
            p.stock_red
        } else if idx.chg < 0.0 {
            p.ok
        } else {
            p.ink_2
        };
        let sign = if idx.chg > 0.0 { "+" } else { "" };
        row = row.child(
            h_flex()
                .gap_1p5()
                .items_baseline()
                .child(div().text_color(p.ink_2).child(idx.nm.clone()))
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

    // 两市成交额 + 放量/缩量
    if m.amt > 0.0 {
        let mut amt_box = h_flex()
            .gap_1p5()
            .items_baseline()
            .pl_2()
            .border_l_1()
            .border_color(p.line)
            .child(div().text_color(p.ink_3).child("两市"))
            .child(
                div()
                    .font_family("JetBrains Mono")
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.ink)
                    .child(format_amt_yuan(m.amt)),
            );

        if let Some(vol) = &m.vol {
            let (tag_label, vol_color) = match vol.tag.as_str() {
                "more" => ("▲放量", p.stock_red),
                "less" => ("▼缩量", p.ok),
                _ => ("平量", p.ink_3),
            };
            let diff_str = format_diff_yuan(vol.diff);
            let pct_sign = if vol.ratio > 0.0 { "+" } else { "" };
            let pct_str = format!("{pct_sign}{:.1}%", vol.ratio * 100.0);
            amt_box = amt_box.child(
                div()
                    .font_family("JetBrains Mono")
                    .text_color(vol_color)
                    .child(format!("{tag_label} {diff_str} ({pct_str})")),
            );
        }
        row = row.child(amt_box);
    }

    // 韩国 KOSPI（若存在）
    if let Some(kospi) = &m.kospi {
        let k_color = if kospi.chg > 0.0 {
            p.stock_red
        } else if kospi.chg < 0.0 {
            p.ok
        } else {
            p.ink_2
        };
        let sign = if kospi.chg > 0.0 { "+" } else { "" };
        row = row.child(
            h_flex()
                .gap_1p5()
                .items_baseline()
                .pl_2()
                .border_l_1()
                .border_color(p.line)
                .child(div().text_color(p.ink_3).child("KOSPI"))
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_color(k_color)
                        .child(format!("{sign}{:.2}%", kospi.chg)),
                ),
        );
    }

    // 右侧时间戳
    if !m.at.is_empty() {
        row = row.child(
            div()
                .ml_auto()
                .font_family("JetBrains Mono")
                .text_color(p.ink_3)
                .child(m.at.clone()),
        );
    }

    row.into_any_element()
}
