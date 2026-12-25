//! 历史日期快捷跳转弹窗（快捷项 + 库内有记录日期列表）。

use gpui_kit::component::button::*;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::DitingPalette;
use crate::utils::content::weekday_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateFilter {
    /// 查看指定单日（`YYYY-MM-DD`）
    Single(String),
    /// 查看最近 N 天（含今天）
    RecentDays(u32),
}

impl DateFilter {
    pub fn chip_label(&self) -> String {
        match self {
            DateFilter::Single(d) => {
                if d.len() >= 10 {
                    d[5..10].to_string()
                } else {
                    d.clone()
                }
            }
            DateFilter::RecentDays(n) => format!("近{n}天"),
        }
    }
}

pub enum DatePickerAction {
    Close,
    ClearToLive,
    SelectSingle(String),
    SelectOffsetDays(i64),
    SelectRecentDays(u32),
}

pub struct DatePickerProps<'a> {
    pub current: Option<&'a DateFilter>,
    pub dates: &'a [(String, u64)],
    pub palette: &'a DitingPalette,
}

pub fn render_date_picker_modal(
    props: DatePickerProps<'_>,
    on_action: impl Fn(DatePickerAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let on_bg = on_action.clone();
    let on_close = on_action.clone();
    let on_live = on_action.clone();
    let on_d0 = on_action.clone();
    let on_d1 = on_action.clone();
    let on_d3 = on_action.clone();
    let on_d7 = on_action.clone();
    let on_r7 = on_action.clone();

    let make_quick = |id: &'static str,
                      label: &'static str,
                      active: bool,
                      cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .text_xs()
            .cursor_pointer()
            .border_1()
            .border_color(if active { p.accent } else { p.line })
            .bg(if active { p.accent_soft } else { p.bg })
            .text_color(if active { p.accent } else { p.ink })
            .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
            .on_click(move |_, w, cx| cb(w, cx))
            .child(label)
    };

    let quick_row = h_flex()
        .w_full()
        .gap_2()
        .flex_wrap()
        .child(make_quick(
            "dp-live",
            "返回实时流",
            props.current.is_none(),
            Box::new(move |w, cx| on_live(DatePickerAction::ClearToLive, w, cx)),
        ))
        .child(make_quick(
            "dp-d0",
            "今天",
            false,
            Box::new(move |w, cx| on_d0(DatePickerAction::SelectOffsetDays(0), w, cx)),
        ))
        .child(make_quick(
            "dp-d1",
            "昨天",
            false,
            Box::new(move |w, cx| on_d1(DatePickerAction::SelectOffsetDays(-1), w, cx)),
        ))
        .child(make_quick(
            "dp-d3",
            "3 天前",
            false,
            Box::new(move |w, cx| on_d3(DatePickerAction::SelectOffsetDays(-3), w, cx)),
        ))
        .child(make_quick(
            "dp-d7",
            "7 天前",
            false,
            Box::new(move |w, cx| on_d7(DatePickerAction::SelectOffsetDays(-7), w, cx)),
        ))
        .child(make_quick(
            "dp-r7",
            "近 7 天",
            matches!(props.current, Some(DateFilter::RecentDays(7))),
            Box::new(move |w, cx| on_r7(DatePickerAction::SelectRecentDays(7), w, cx)),
        ));

    let mut date_grid = h_flex().w_full().gap_2().flex_wrap();
    for (d, cnt) in props.dates {
        let active = matches!(props.current, Some(DateFilter::Single(cur)) if cur == d);
        let wd = weekday_of(d);
        let d_owned = d.clone();
        let on_sel = on_action.clone();
        date_grid = date_grid.child(
            h_flex()
                .id(SharedString::from(format!("dp-date-{d}")))
                .w(px(164.0))
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .items_center()
                .justify_between()
                .border_1()
                .border_color(if active { p.accent } else { p.line })
                .bg(if active { p.accent_soft } else { p.bg })
                .hover(|s| s.bg(if active { p.accent_soft } else { p.hover }))
                .on_click(move |_, w, cx| {
                    on_sel(DatePickerAction::SelectSingle(d_owned.clone()), w, cx)
                })
                .child(
                    h_flex()
                        .gap_1()
                        .items_baseline()
                        .child(
                            div()
                                .font_family("JetBrains Mono")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { p.accent } else { p.ink })
                                .child(d.clone()),
                        )
                        .child(div().text_xs().text_color(p.ink_3).child(wd)),
                )
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_xs()
                        .text_color(if active { p.accent } else { p.ink_3 })
                        .child(format!("{cnt}")),
                ),
        );
    }

    div()
        .id("date-picker-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x090b1099))
        .flex()
        .items_center()
        .justify_center()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            on_bg(DatePickerAction::Close, w, cx);
        })
        .child(
            v_flex()
                .w(px(560.0))
                .max_w(px(600.0))
                .h(px(460.0))
                .rounded_xl()
                .bg(p.card)
                .border_1()
                .border_color(p.line_strong)
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_3()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink)
                                .child("按日期查看历史"),
                        )
                        .child(
                            Button::new("dp-close")
                                .ghost()
                                .small()
                                .label("关闭")
                                .on_click(move |_, w, cx| on_close(DatePickerAction::Close, w, cx)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(p.line)
                        .child(quick_row),
                )
                .child(
                    div()
                        .id("dp-dates-scroll")
                        .flex_1()
                        .w_full()
                        .overflow_y_scrollbar()
                        .p_4()
                        .when(props.dates.is_empty(), |el| {
                            el.child(
                                div()
                                    .py_8()
                                    .text_center()
                                    .text_sm()
                                    .text_color(p.ink_3)
                                    .child("暂无历史记录"),
                            )
                        })
                        .when(!props.dates.is_empty(), |el| el.child(date_grid)),
                ),
        )
        .into_any_element()
}
