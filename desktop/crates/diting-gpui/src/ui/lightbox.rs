//! 配图全屏灯箱（支持左右切换、滚轮/按钮缩放、Esc 关闭、在资源管理器中定位）。

use std::path::PathBuf;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone)]
pub struct LightboxState {
    pub urls: Vec<String>,
    pub index: usize,
    pub zoom: f32,
}

impl LightboxState {
    pub fn open(urls: Vec<String>, index: usize) -> Option<Self> {
        if urls.is_empty() {
            return None;
        }
        let idx = index.min(urls.len() - 1);
        Some(Self {
            urls,
            index: idx,
            zoom: 1.0,
        })
    }

    pub fn current_url(&self) -> Option<&str> {
        self.urls.get(self.index).map(String::as_str)
    }

    pub fn prev(&mut self) {
        if !self.urls.is_empty() {
            self.index = if self.index == 0 {
                self.urls.len() - 1
            } else {
                self.index - 1
            };
            self.zoom = 1.0;
        }
    }

    pub fn next(&mut self) {
        if !self.urls.is_empty() {
            self.index = (self.index + 1) % self.urls.len();
            self.zoom = 1.0;
        }
    }

    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom + 0.25).min(3.0);
    }

    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom - 0.25).max(0.5);
    }

    pub fn zoom_reset(&mut self) {
        self.zoom = 1.0;
    }
}

pub enum LightboxAction {
    Close,
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    OpenLocalFile(PathBuf),
}

pub fn render_lightbox(
    lb: &LightboxState,
    local_path: Option<PathBuf>,
    on_action: impl Fn(LightboxAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let total = lb.urls.len();
    let idx_label = format!("{} / {}", lb.index + 1, total);
    let zoom_label = format!("{}%", (lb.zoom * 100.0).round() as u32);
    let max_w = px(920.0 * lb.zoom);
    let max_h = px(620.0 * lb.zoom);

    let on_bg = on_action.clone();
    let on_prev = on_action.clone();
    let on_next = on_action.clone();
    let on_zi = on_action.clone();
    let on_zo = on_action.clone();
    let on_zr = on_action.clone();
    let on_close = on_action.clone();

    let make_lb_btn = |id: &'static str,
                       label: &'static str,
                       cb: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(rgba(0xffffff22))
            .text_xs()
            .text_color(rgb(0xffffff))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff3d)))
            .on_click(move |_, w, cx| cb(w, cx))
            .child(label)
    };

    let mut top_bar = h_flex()
        .w_full()
        .px_4()
        .py_2()
        .items_center()
        .justify_between()
        .bg(rgba(0x0b0e14e0))
        .child(
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_sm()
                        .text_color(rgb(0xffffff))
                        .child(idx_label),
                )
                .child(
                    div()
                        .font_family("JetBrains Mono")
                        .text_xs()
                        .text_color(rgba(0xffffffc8))
                        .child(zoom_label),
                ),
        )
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(make_lb_btn(
                    "lb-zoom-out",
                    "−",
                    Box::new(move |w, cx| on_zo(LightboxAction::ZoomOut, w, cx)),
                ))
                .child(make_lb_btn(
                    "lb-zoom-reset",
                    "1:1",
                    Box::new(move |w, cx| on_zr(LightboxAction::ZoomReset, w, cx)),
                ))
                .child(make_lb_btn(
                    "lb-zoom-in",
                    "+",
                    Box::new(move |w, cx| on_zi(LightboxAction::ZoomIn, w, cx)),
                ))
                .when_some(local_path.clone(), |row, path| {
                    let on_open = on_action.clone();
                    row.child(make_lb_btn(
                        "lb-open-file",
                        "打开原图",
                        Box::new(move |w, cx| {
                            on_open(LightboxAction::OpenLocalFile(path.clone()), w, cx)
                        }),
                    ))
                })
                .child(make_lb_btn(
                    "lb-close",
                    "关闭 (Esc)",
                    Box::new(move |w, cx| on_close(LightboxAction::Close, w, cx)),
                )),
        );

    let img_body = if let Some(path) = local_path {
        div()
            .flex()
            .items_center()
            .justify_center()
            .child(
                img(path)
                    .max_w(max_w)
                    .max_h(max_h)
                    .object_fit(ObjectFit::Contain)
                    .rounded_md(),
            )
            .into_any_element()
    } else {
        div()
            .px_6()
            .py_4()
            .rounded_md()
            .bg(rgba(0x1a1e27ee))
            .text_color(rgb(0xe8ebf1))
            .text_sm()
            .child("正在下载配图…")
            .into_any_element()
    };

    top_bar = top_bar.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    div()
        .id("diting-lightbox-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x090b10dd))
        .v_flex()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            on_bg(LightboxAction::Close, w, cx);
        })
        .child(top_bar)
        .child(
            h_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_between()
                .px_4()
                .child(div().when(total > 1, |el| {
                    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("lb-prev")
                                .secondary()
                                .label("‹")
                                .on_click(move |_, w, cx| on_prev(LightboxAction::Prev, w, cx)),
                        )
                }))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(img_body),
                )
                .child(div().when(total > 1, |el| {
                    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("lb-next")
                                .secondary()
                                .label("›")
                                .on_click(move |_, w, cx| on_next(LightboxAction::Next, w, cx)),
                        )
                })),
        )
        .into_any_element()
}
