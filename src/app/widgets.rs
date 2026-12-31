use gpui::{
    AnyElement, Div, ElementId, Entity, FontWeight, Hsla, SharedString, Stateful, div, prelude::*,
    px, rgb,
};

use crate::db::{Cell, CellKind, ColumnInfo, Engine};
use crate::editor::TextInput;
use crate::i18n::{Language, tr};
use crate::theme;

pub(crate) fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .h(px(28.))
        .px_3()
        .rounded_md()
        .bg(theme::accent())
        .text_color(rgb(0xffffff))
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .hover(|style| style.bg(theme::accent_hover()))
        .child(label)
}

pub(crate) fn ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .h(px(28.))
        .px_3()
        .rounded_md()
        .border_1()
        .border_color(theme::border())
        .bg(theme::panel_alt())
        .text_color(theme::text())
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(theme::panel_hover())
                .border_color(theme::border_strong())
        })
        .child(label)
}

pub(crate) fn tiny_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.))
        .px(px(8.))
        .rounded_md()
        .border_1()
        .border_color(theme::border())
        .bg(theme::panel_alt())
        .text_color(theme::text())
        .text_xs()
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(theme::panel_hover())
                .border_color(theme::border_strong())
        })
        .child(label)
}

pub(crate) fn engine_badge(engine: Engine) -> impl IntoElement {
    let color = Hsla::from(theme::engine_color(engine));
    div()
        .flex_none()
        .size(px(24.))
        .rounded_md()
        .bg(color.opacity(0.16))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(engine.badge_letter())
}

pub(crate) fn field(
    label: &'static str,
    input: &Entity<TextInput>,
    hint: impl Into<SharedString>,
) -> impl IntoElement {
    let hint: SharedString = hint.into();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(label),
        )
        .child(
            div()
                .px_3()
                .py(px(6.))
                .rounded_md()
                .bg(theme::bg())
                .border_1()
                .border_color(theme::border())
                .hover(|style| style.border_color(theme::border_strong()))
                .child(input.clone()),
        )
        .child(div().text_xs().text_color(theme::faint()).child(hint))
}

pub(crate) fn compute_widths(columns: &[ColumnInfo], rows: &[Vec<Cell>]) -> Vec<f32> {
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let mut chars = column
                .name
                .chars()
                .count()
                .max(column.type_name.chars().count())
                .max(8);
            for row in rows.iter().take(super::MAX_DISPLAY_ROWS) {
                if let Some(cell) = row.get(index) {
                    chars = chars.max(cell.text.chars().count().min(48));
                }
            }
            (chars as f32 * 7.4 + 28.0).clamp(96.0, 360.0)
        })
        .collect()
}

pub(crate) fn cell_color(kind: &CellKind) -> gpui::Rgba {
    match kind {
        CellKind::Null => theme::null_color(),
        CellKind::Number => theme::number_color(),
        CellKind::Bool => theme::bool_color(),
        CellKind::Temporal => theme::temporal_color(),
        CellKind::Binary => theme::binary_color(),
        CellKind::Json => theme::json_color(),
        CellKind::Other => theme::muted(),
        CellKind::Text => theme::text(),
    }
}

pub(crate) fn single_line_preview(sql: &str, max_chars: usize) -> String {
    let collapsed = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let mut short: String = collapsed.chars().take(max_chars).collect();
        short.push('…');
        short
    } else {
        collapsed
    }
}

pub(crate) fn render_error_view(message: &str, language: Language) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .p_4()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.)).rounded_full().bg(theme::danger()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::danger())
                        .child(tr(language, "Error", "错误")),
                ),
        )
        .child(
            div()
                .id("error-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .rounded_md()
                .border_1()
                .border_color(theme::tint(theme::danger(), 0.35))
                .bg(theme::tint(theme::danger(), 0.08))
                .p_3()
                .font_family(theme::MONO_FONT)
                .text_size(px(12.))
                .text_color(rgb(0xffb4b4))
                .whitespace_normal()
                .child(message.to_string()),
        )
        .into_any_element()
}

pub(crate) fn render_message(title: &'static str, subtitle: &'static str) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
        .child(div().text_xs().text_color(theme::muted()).child(subtitle))
        .into_any_element()
}

pub(crate) fn render_welcome(language: Language) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .px_8()
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::BOLD)
                .child(tr(language, "Connect to a database", "连接数据库")),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme::muted())
                .text_center()
                .child(tr(
                    language,
                    "Pick a connection from the sidebar, or create a new one. DBHub supports SQLite, PostgreSQL, MySQL / MariaDB and Redis.",
                    "从侧边栏选择一个连接，或新建连接。DBHub 支持 SQLite、PostgreSQL、MySQL / MariaDB 与 Redis。",
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(Engine::ALL.iter().map(|engine| {
                    let color = theme::engine_color(*engine);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(theme::panel())
                        .border_1()
                        .border_color(theme::border())
                        .text_xs()
                        .text_color(theme::muted())
                        .child(div().size(px(7.)).rounded_full().bg(color))
                        .child(engine.label())
                })),
        )
        .into_any_element()
}
