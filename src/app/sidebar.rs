use gpui::{AnyElement, ElementId, FontWeight, div, prelude::*, px, rgb, rgba};

use crate::db::Engine;
use crate::i18n::{Language, tr};
use crate::theme;

use super::DbHub;
use super::widgets::*;

impl DbHub {
    pub(crate) fn render_language_toggle(&self, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let active = self.language;
        let mut segments: Vec<AnyElement> = Vec::new();
        for (id, label, language) in [
            ("lang-zh", "中文", Language::Zh),
            ("lang-en", "EN", Language::En),
        ] {
            let selected = language == active;
            segments.push(
                div()
                    .id(id)
                    .px(px(7.))
                    .py(px(3.))
                    .text_xs()
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if selected {
                        theme::text()
                    } else {
                        theme::faint()
                    })
                    .bg(if selected {
                        theme::panel_hover()
                    } else {
                        theme::panel()
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(theme::panel_hover()).text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_language(language, cx)))
                    .child(label)
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .children(segments)
    }

    pub(crate) fn render_sidebar(&self, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let connected_index = self.connected.as_ref().map(|session| session.index);
        let selected_redis_key = self
            .redis_state
            .selected
            .as_ref()
            .map(|selection| selection.key.clone());
        let mut items: Vec<AnyElement> = Vec::new();

        for (index, config) in self.connections.iter().enumerate() {
            let is_connected = connected_index == Some(index);
            let is_connecting = self.connecting == Some(index);
            let engine_color = theme::engine_color(config.engine);
            let name = config.name.clone();
            let subtitle = config.endpoint();

            let row = div()
                .id(ElementId::named_usize("connection", index))
                .mx_2()
                .mb_1()
                .px_2()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(if is_connected {
                    theme::border_strong()
                } else {
                    rgba(0x00000000)
                })
                .bg(if is_connected {
                    theme::panel_alt()
                } else {
                    theme::sidebar_bg()
                })
                .hover(|style| style.bg(theme::panel()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .on_click(cx.listener(move |this, _, _window, cx| {
                    cx.stop_propagation();
                    this.connect_to(index, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .size(px(24.))
                        .rounded_md()
                        .bg(theme::tint(engine_color, 0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(engine_color)
                        .child(config.engine.badge_letter()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .when(is_connected, |element| element.text_color(theme::accent()))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::faint())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(subtitle),
                        ),
                )
                .when(is_connecting, |element| {
                    element.child(div().text_xs().text_color(theme::warning()).child("…"))
                })
                .when(is_connected, |element| {
                    element.child(
                        div()
                            .flex_none()
                            .size(px(7.))
                            .rounded_full()
                            .bg(theme::success()),
                    )
                })
                .child(
                    div()
                        .id(ElementId::named_usize("edit-connection", index))
                        .px_1()
                        .rounded_sm()
                        .text_xs()
                        .text_color(theme::muted())
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::panel_hover()).text_color(theme::text()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.edit_connection(index, window, cx);
                        }))
                        .child(tr(self.language, "Edit", "编辑")),
                )
                .child(
                    div()
                        .id(ElementId::named_usize("delete-connection", index))
                        .px_1()
                        .rounded_sm()
                        .text_xs()
                        .text_color(theme::muted())
                        .cursor_pointer()
                        .hover(|style| {
                            style
                                .bg(theme::tint(theme::danger(), 0.16))
                                .text_color(theme::danger())
                        })
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            cx.stop_propagation();
                            this.delete_connection(index, cx);
                        }))
                        .child("×"),
                );

            items.push(row.into_any_element());

            if is_connected && let Some(session) = &self.connected {
                if session.engine == Engine::Redis {
                    if self.redis_state.keys_loading {
                        items.push(
                            div()
                                .px_4()
                                .py_1()
                                .text_xs()
                                .text_color(theme::faint())
                                .child(tr(self.language, "Loading keys…", "正在加载键…"))
                                .into_any_element(),
                        );
                    } else if self.redis_state.keys.is_empty() {
                        items.push(
                            div()
                                .px_4()
                                .py_1()
                                .text_xs()
                                .text_color(theme::faint())
                                .child(tr(self.language, "No keys found", "没有找到键"))
                                .into_any_element(),
                        );
                    } else {
                        items.push(
                            div()
                                .px_4()
                                .py_1()
                                .text_xs()
                                .text_color(theme::faint())
                                .child(match self.language {
                                    Language::Zh => {
                                        format!("键 · {}", self.redis_state.keys.len())
                                    }
                                    Language::En => {
                                        format!("KEYS · {}", self.redis_state.keys.len())
                                    }
                                })
                                .into_any_element(),
                        );
                        for (key_index, info) in self.redis_state.keys.iter().enumerate() {
                            let key = info.key.clone();
                            let kind_letter = redis_kind_letter(&info.kind);
                            let selected = selected_redis_key.as_deref() == Some(info.key.as_str());
                            items.push(
                                div()
                                    .id(ElementId::named_usize("redis-key", key_index))
                                    .mx_2()
                                    .px_2()
                                    .py(px(4.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .when(selected, |element| element.bg(theme::panel_alt()))
                                    .hover(|style| style.bg(theme::panel()))
                                    .on_click(cx.listener(move |this, _, _window, cx| {
                                        cx.stop_propagation();
                                        this.select_redis_key(key.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(28.))
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::warning())
                                            .child(kind_letter),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(theme::MONO_FONT)
                                            .text_xs()
                                            .text_color(if selected {
                                                theme::accent()
                                            } else {
                                                theme::text()
                                            })
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(info.key.clone()),
                                    )
                                    .into_any_element(),
                            );
                        }
                    }
                    continue;
                }

                if let Some(error) = &session.schema_error {
                    items.push(
                        div()
                            .mx_3()
                            .mb_1()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(theme::tint(theme::danger(), 0.12))
                            .text_xs()
                            .text_color(theme::danger())
                            .child(format!(
                                "{}: {error}",
                                tr(self.language, "Schema", "表结构")
                            ))
                            .into_any_element(),
                    );
                }

                if session.schema.is_empty() && session.schema_error.is_none() {
                    items.push(
                        div()
                            .px_4()
                            .py_1()
                            .text_xs()
                            .text_color(theme::faint())
                            .child(tr(self.language, "No tables found", "未找到表"))
                            .into_any_element(),
                    );
                }

                for (table_index, table) in session.schema.iter().enumerate() {
                    let key = table.qualified_name.clone();
                    let expanded = self.expanded_tables.contains(&key);
                    let display = table.display_name();
                    let icon = if table.is_view { "◇" } else { "▦" };
                    let table_for_click = table.clone();
                    let key_for_toggle = key.clone();

                    let header = div()
                        .id(ElementId::named_usize("table", table_index))
                        .mx_2()
                        .pl(px(4.))
                        .pr_2()
                        .py(px(4.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::panel()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_table(table_for_click.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .id(ElementId::named_usize("table-toggle", table_index))
                                .flex_none()
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .text_xs()
                                .text_color(theme::faint())
                                .cursor_pointer()
                                .hover(|style| {
                                    style.bg(theme::panel_hover()).text_color(theme::text())
                                })
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_table(&key_for_toggle, cx);
                                }))
                                .child(if expanded { "▾" } else { "▸" }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme::faint())
                                .child(icon),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(theme::text())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(display),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme::faint())
                                .child(table.columns.len().to_string()),
                        );

                    items.push(header.into_any_element());

                    if expanded {
                        for column in &table.columns {
                            let mut text = format!(
                                "{}{}  {}",
                                if column.primary_key { "* " } else { "" },
                                column.name,
                                column.data_type
                            );
                            if !column.nullable {
                                text.push_str(tr(self.language, " · not null", " · 非空"));
                            }
                            if let Some(default) = &column.default {
                                text.push_str(&format!(" = {default}"));
                            }
                            items.push(
                                div()
                                    .pl(px(44.))
                                    .pr_4()
                                    .py(px(2.))
                                    .text_xs()
                                    .text_color(if column.primary_key {
                                        theme::warning()
                                    } else {
                                        theme::muted()
                                    })
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(text)
                                    .into_any_element(),
                            );
                        }
                    }
                }
            }
        }

        if self.connections.is_empty() {
            items.push(
                div()
                    .px_4()
                    .py_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr(self.language, "No connections yet", "还没有连接")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::faint())
                            .text_center()
                            .child(tr(
                                self.language,
                                "Click + to add a SQLite, PostgreSQL, MySQL / MariaDB or Redis connection.",
                                "点击 + 添加 SQLite、PostgreSQL、MySQL / MariaDB 或 Redis 连接。",
                            )),
                    )
                    .into_any_element(),
            );
        }

        div()
            .w(px(280.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::sidebar_bg())
            .border_r_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(24.))
                                    .rounded_md()
                                    .bg(theme::accent())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .child("D"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .child("DBHub"),
                                    )
                                    .child(div().text_xs().text_color(theme::faint()).child(tr(
                                        self.language,
                                        "Database Studio",
                                        "数据库工作台",
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.render_language_toggle(cx))
                            .child(
                                div()
                                    .id("new-connection")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded_md()
                                    .bg(theme::panel_alt())
                                    .border_1()
                                    .border_color(theme::border())
                                    .cursor_pointer()
                                    .text_color(theme::text())
                                    .hover(|style| {
                                        style
                                            .bg(theme::panel_hover())
                                            .border_color(theme::border_strong())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_new_connection_dialog(window, cx)
                                    }))
                                    .child("+"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py_2()
                    .children(items),
            )
            .child(self.render_history(cx))
    }

    pub(crate) fn render_history(&self, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, entry) in self.history.iter().take(30).enumerate() {
            let preview = single_line_preview(&entry.sql, 64);
            let color = if entry.ok {
                theme::success()
            } else {
                theme::danger()
            };
            let sql = entry.sql.clone();
            let failed = tr(self.language, "failed", "失败");
            let tooltip = match &entry.summary {
                Some(summary) => {
                    format!("{} · {} ms", summary.text(self.language), entry.elapsed_ms)
                }
                None => format!("{failed} · {} ms", entry.elapsed_ms),
            };
            rows.push(
                div()
                    .id(ElementId::named_usize("history", index))
                    .mx_2()
                    .mb_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|style| style.bg(theme::panel_alt()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.load_history(sql.clone(), window, cx);
                    }))
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(preview),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme::faint())
                            .child(tooltip),
                    )
                    .into_any_element(),
            );
        }

        if rows.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(tr(
                        self.language,
                        "Query history will appear here.",
                        "查询历史会显示在这里。",
                    ))
                    .into_any_element(),
            );
        }

        div()
            .flex_none()
            .h(px(170.))
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::faint())
                    .child(tr(self.language, "HISTORY", "历史记录")),
            )
            .child(
                div()
                    .id("history-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_1()
                    .children(rows),
            )
    }
}

fn redis_kind_letter(kind: &str) -> &'static str {
    match kind {
        "string" => "S",
        "list" => "L",
        "set" => "Set",
        "hash" => "H",
        "zset" => "Z",
        "stream" => "St",
        "none" => "-",
        _ => "?",
    }
}
