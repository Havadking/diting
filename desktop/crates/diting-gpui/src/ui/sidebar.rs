//! 左侧边栏（全部动态、按分组折叠、未分组、用户计数与窄轨 `rail` 模式）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use diting_core::models::{GroupConfig, UserConfig};
use diting_core::ui_prefs::FeedFilter;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{parse_hex_color, ui_scale, DitingPalette};
use crate::utils::content::user_initial;

pub const UNGROUPED_KEY: &str = "__ungrouped__";

pub enum SidebarAction {
    SelectAll,
    SelectGroup(String),
    SelectUser(String),
    ToggleGroupFold(String),
    ToggleRail,
}

pub struct SidebarProps<'a> {
    pub rail: bool,
    pub ui_zoom: u16,
    pub ui_font_size: u16,
    pub users: &'a [UserConfig],
    pub groups: &'a [GroupConfig],
    pub filter: &'a FeedFilter,
    pub group_fold: &'a HashSet<String>,
    pub user_counts: &'a HashMap<String, usize>,
    pub avatars: &'a HashMap<String, PathBuf>,
    pub total_visible: usize,
    pub palette: &'a DitingPalette,
}

pub fn render_sidebar(
    props: SidebarProps<'_>,
    on_action: impl Fn(SidebarAction, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = props.palette;
    let u_scale = ui_scale(props.ui_zoom, props.ui_font_size);
    let width = if props.rail {
        px((56.0 * u_scale.clamp(0.95, 1.2)).round())
    } else {
        px((216.0 * u_scale.clamp(0.9, 1.35)).round())
    };

    let is_all_active = props.filter.user.is_none() && props.filter.group.is_none();
    let on_all = on_action.clone();
    let on_rail = on_action.clone();

    let mut list_col = v_flex().flex_1().w_full().gap_1().p_2();

    // 全部动态入口
    list_col = list_col.child(
        div()
            .id("side-all")
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(if is_all_active {
                p.accent_soft
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if is_all_active { p.accent } else { p.ink })
            .hover(|s| {
                s.bg(if is_all_active {
                    p.accent_soft
                } else {
                    p.hover
                })
            })
            .on_click(move |_, w, cx| on_all(SidebarAction::SelectAll, w, cx))
            .child(if props.rail {
                div()
                    .w_full()
                    .text_center()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("全")
                    .into_any_element()
            } else {
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("全部动态"),
                    )
                    .child(
                        div()
                            .font_family("JetBrains Mono")
                            .text_xs()
                            .text_color(if is_all_active { p.accent } else { p.ink_3 })
                            .child(props.total_visible.to_string()),
                    )
                    .into_any_element()
            }),
    );

    // 按分组聚合用户
    let mut grouped: Vec<(Option<&GroupConfig>, Vec<&UserConfig>)> = Vec::new();
    for g in props.groups {
        let members: Vec<&UserConfig> = props
            .users
            .iter()
            .filter(|u| u.group.as_deref() == Some(g.name.as_str()))
            .collect();
        if !members.is_empty() {
            grouped.push((Some(g), members));
        }
    }
    let ungrouped: Vec<&UserConfig> = props
        .users
        .iter()
        .filter(|u| {
            u.group
                .as_deref()
                .map(|g| g.is_empty() || !props.groups.iter().any(|cfg| cfg.name == g))
                .unwrap_or(true)
        })
        .collect();
    if !ungrouped.is_empty() {
        grouped.push((None, ungrouped));
    }

    for (group_opt, members) in grouped {
        let (group_key, group_label, group_color) = match group_opt {
            Some(g) => (
                g.name.clone(),
                g.name.clone(),
                g.color.as_deref().and_then(parse_hex_color),
            ),
            None => (UNGROUPED_KEY.to_string(), "未分组".to_string(), None),
        };
        let is_folded = props.group_fold.contains(&group_key);
        let is_group_active =
            props.filter.user.is_none() && props.filter.group.as_deref() == Some(group_key.as_str());
        let group_count: usize = members
            .iter()
            .map(|u| props.user_counts.get(&u.name).copied().unwrap_or(0))
            .sum();

        if props.rail {
            // 窄轨模式下保留分组分隔线与 2 字分组徽标（点击同样可筛选该分组）
            let short_label: String = group_label.chars().take(2).collect();
            let gk_sel = group_key.clone();
            let on_sel = on_action.clone();
            let grp_fg = if is_group_active {
                p.accent
            } else {
                group_color.unwrap_or(p.ink_3)
            };
            list_col = list_col.child(
                v_flex()
                    .id(SharedString::from(format!("rail-grp-{group_key}")))
                    .w_full()
                    .mt_2()
                    .py_0p5()
                    .gap_0p5()
                    .items_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(if is_group_active {
                        p.accent_soft
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(p.hover))
                    .on_click(move |_, w, cx| {
                        on_sel(SidebarAction::SelectGroup(gk_sel.clone()), w, cx);
                    })
                    .child(div().w(px(24.0)).h(px(2.0)).rounded_full().bg(grp_fg.opacity(0.65)))
                    .child(
                        div()
                            .text_size(px((10.0 * u_scale).clamp(9.0, 14.0)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(grp_fg)
                            .child(short_label),
                    ),
            );
        } else {
            let gk_fold = group_key.clone();
            let gk_sel = group_key.clone();
            let on_fold = on_action.clone();
            let on_sel = on_action.clone();

            list_col = list_col.child(
                h_flex()
                    .w_full()
                    .mt_2()
                    .px_1p5()
                    .py_1()
                    .rounded_md()
                    .items_center()
                    .justify_between()
                    .bg(if is_group_active {
                        p.accent_soft
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| {
                        s.bg(if is_group_active {
                            p.accent_soft
                        } else {
                            p.hover
                        })
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("fold-{group_key}")))
                                    .w(px(16.0))
                                    .text_center()
                                    .text_xs()
                                    .text_color(p.ink_3)
                                    .cursor_pointer()
                                    .on_click(move |_, w, cx| {
                                        on_fold(SidebarAction::ToggleGroupFold(gk_fold.clone()), w, cx);
                                    })
                                    .child(if is_folded { "▸" } else { "▾" }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("grp-{group_key}")))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_group_active {
                                        p.accent
                                    } else {
                                        group_color.unwrap_or(p.ink_3)
                                    })
                                    .on_click(move |_, w, cx| {
                                        on_sel(SidebarAction::SelectGroup(gk_sel.clone()), w, cx);
                                    })
                                    .child(group_label),
                            ),
                    )
                    .child(
                        div()
                            .font_family("JetBrains Mono")
                            .text_xs()
                            .text_color(p.ink_3)
                            .child(group_count.to_string()),
                    ),
            );
        }

        if !is_folded || props.rail {
            for u in members {
                let is_user_active = props.filter.user.as_deref() == Some(u.name.as_str());
                let dot_color = u
                    .color
                    .as_deref()
                    .and_then(parse_hex_color)
                    .unwrap_or(p.accent);
                let count = props.user_counts.get(&u.name).copied().unwrap_or(0);
                let avatar_path = props.avatars.get(&u.source.skey(&u.uid)).cloned();
                let uname = u.name.clone();
                let on_u = on_action.clone();

                list_col = list_col.child(
                    div()
                        .id(SharedString::from(format!("user-{}", u.name)))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_user_active {
                            p.accent_soft
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(|s| {
                            s.bg(if is_user_active {
                                p.accent_soft
                            } else {
                                p.hover
                            })
                        })
                        .on_click(move |_, w, cx| {
                            on_u(SidebarAction::SelectUser(uname.clone()), w, cx);
                        })
                        .child(if props.rail {
                            if let Some(path) = avatar_path {
                                div()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .mx_auto()
                                    .rounded_full()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(if is_user_active {
                                        p.accent
                                    } else {
                                        dot_color.opacity(0.55)
                                    })
                                    .child(
                                        img(path)
                                            .size_full()
                                            .rounded_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .mx_auto()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(dot_color.opacity(0.16))
                                    .text_color(dot_color)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(user_initial(&u.name))
                                    .into_any_element()
                            }
                        } else {
                            let side_mark: AnyElement = if let Some(path) = avatar_path {
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .border_1()
                                    .border_color(dot_color.opacity(0.55))
                                    .child(
                                        img(path)
                                            .size_full()
                                            .rounded_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded_full()
                                            .bg(dot_color),
                                    )
                                    .into_any_element()
                            };
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .overflow_x_hidden()
                                        .child(side_mark)
                                        .child(
                                            div()
                                                .text_sm()
                                                .truncate()
                                                .text_color(if is_user_active {
                                                    p.accent
                                                } else if u.hidden {
                                                    p.ink_3
                                                } else {
                                                    p.ink
                                                })
                                                .child(u.name.clone()),
                                        )
                                        .when(u.mute, |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.ink_3)
                                                    .child("静"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family("JetBrains Mono")
                                        .text_xs()
                                        .text_color(if is_user_active { p.accent } else { p.ink_3 })
                                        .child(count.to_string()),
                                )
                                .into_any_element()
                        }),
                );
            }
        }
    }

    // 底部窄轨折叠切换按钮
    let footer = div()
        .w_full()
        .p_2()
        .border_t_1()
        .border_color(p.line)
        .child(
            div()
                .id("side-toggle-rail")
                .w_full()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(p.ink_3)
                .text_center()
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .on_click(move |_, w, cx| on_rail(SidebarAction::ToggleRail, w, cx))
                .child(if props.rail { "»" } else { "« 收起侧栏" }),
        );

    v_flex()
        .w(width)
        .h_full()
        .flex_shrink_0()
        .rounded(px(10.0))
        .bg(p.side_bg)
        .border_1()
        .border_color(p.line)
        .shadow_xs()
        .overflow_hidden()
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .overflow_y_scrollbar()
                .child(list_col),
        )
        .child(footer)
        .into_any_element()
}
