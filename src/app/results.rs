use gpui::{AnyElement, Context, FontWeight, Hsla, div, prelude::*, px};

use crate::db::{Cell, CellKind, FETCH_LIMIT};
use crate::i18n::tr;
use crate::theme;

use super::widgets::*;
use super::{DbHub, MAX_DISPLAY_ROWS, ReadOnlyReason, ResultView, TableEditContext};

impl DbHub {
    fn grid_editable_context(&self) -> Option<&TableEditContext> {
        self.table_edit
            .as_ref()
            .filter(|context| context.is_editable())
    }

    pub(crate) fn render_editor_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::faint())
                                    .child(tr(self.language, "SQL EDITOR", "SQL 编辑器")),
                            )
                            .child(div().text_xs().text_color(theme::faint()).child(tr(
                                self.language,
                                "Ctrl+Enter to run · Tab to indent",
                                "Ctrl+Enter 运行 · Tab 缩进",
                            ))),
                    )
                    .child(
                        ghost_button("clear-editor", tr(self.language, "Clear", "清空")).on_click(
                            cx.listener(|this, _, window, cx| this.new_query(window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .id("sql-editor-scroll")
                    .h(px(190.))
                    .overflow_y_scroll()
                    .mx_4()
                    .mb_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::border())
                    .child(self.editor.clone()),
            )
    }

    pub(crate) fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let language = self.language;
        let body: AnyElement = if let Some(view) = &self.output {
            self.render_output(view, cx)
        } else if let Some(error) = &self.error {
            render_error_view(error, language)
        } else if self.running || self.mutating {
            render_message(
                tr(
                    language,
                    if self.mutating {
                        "Saving changes…"
                    } else {
                        "Executing query…"
                    },
                    if self.mutating {
                        "正在保存更改…"
                    } else {
                        "正在执行查询…"
                    },
                ),
                tr(
                    language,
                    "Waiting for the database to respond.",
                    "正在等待数据库返回结果。",
                ),
            )
        } else if self.connected.is_some() {
            render_message(
                tr(language, "Ready when you are", "准备就绪"),
                tr(
                    language,
                    "Write a query above, or click a table in the sidebar to preview and edit its rows.",
                    "在上方编写 SQL，或点击侧边栏中的表预览并编辑数据。",
                ),
            )
        } else {
            render_welcome(language)
        };

        div().flex().flex_col().flex_1().min_h_0().child(body)
    }

    fn render_error_banner(&self, error: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2()
            .bg(theme::tint(theme::danger(), 0.12))
            .border_b_1()
            .border_color(theme::tint(theme::danger(), 0.35))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme::danger())
                    .whitespace_normal()
                    .child(error.to_string()),
            )
            .child(
                div()
                    .id("dismiss-error")
                    .px_1()
                    .rounded_sm()
                    .text_xs()
                    .text_color(theme::danger())
                    .cursor_pointer()
                    .hover(|style| style.bg(theme::tint(theme::danger(), 0.2)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    }))
                    .child("×"),
            )
            .into_any_element()
    }

    fn render_output(&self, view: &ResultView, cx: &mut Context<Self>) -> AnyElement {
        let language = self.language;
        let editable = self.grid_editable_context().is_some();
        let read_only_reason = self
            .table_edit
            .as_ref()
            .and_then(|context| context.read_only);
        let display_note = if view.rows.len() > MAX_DISPLAY_ROWS {
            Some(match language {
                crate::i18n::Language::Zh => {
                    format!("显示前 {} 行，共 {} 行", MAX_DISPLAY_ROWS, view.rows.len())
                }
                crate::i18n::Language::En => format!(
                    "showing first {} of {} rows",
                    MAX_DISPLAY_ROWS,
                    view.rows.len()
                ),
            })
        } else if view.summary.truncated {
            Some(match language {
                crate::i18n::Language::Zh => format!("超过 {} 行，已截断", FETCH_LIMIT),
                crate::i18n::Language::En => format!("truncated at {} rows", FETCH_LIMIT),
            })
        } else {
            None
        };

        let mut controls: Vec<AnyElement> = Vec::new();
        if editable {
            controls.push(
                tiny_button("add-row", tr(language, "Add Row", "添加行"))
                    .on_click(cx.listener(|this, _, _, cx| this.add_row(cx)))
                    .into_any_element(),
            );
        }
        if let Some(reason) = read_only_reason {
            let reason_text = match reason {
                ReadOnlyReason::View => tr(language, "Read-only: view", "只读：视图不可编辑"),
                ReadOnlyReason::NoPrimaryKey => tr(
                    language,
                    "Read-only: table has no primary key",
                    "只读：该表没有主键，无法直接编辑",
                ),
            };
            controls.push(
                div()
                    .text_xs()
                    .text_color(theme::warning())
                    .child(reason_text)
                    .into_any_element(),
            );
        } else if editable && self.cell_edit.is_none() {
            controls.push(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(tr(
                        language,
                        "Double-click a cell to edit",
                        "双击单元格编辑",
                    ))
                    .into_any_element(),
            );
        }
        if self.cell_edit.is_some() {
            controls.push(
                div()
                    .text_xs()
                    .text_color(theme::accent())
                    .child(tr(
                        language,
                        "Editing: Enter saves · Esc cancels",
                        "编辑中：Enter 保存 · Esc 取消",
                    ))
                    .into_any_element(),
            );
        }
        if self.mutating {
            controls.push(
                div()
                    .text_xs()
                    .text_color(theme::warning())
                    .child(tr(language, "Saving…", "保存中…"))
                    .into_any_element(),
            );
        }

        let summary_bar = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(theme::success()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(view.summary.text(language)),
                    )
                    .when_some(display_note, |element, note| {
                        element.child(div().text_xs().text_color(theme::warning()).child(note))
                    })
                    .child(div().flex().items_center().gap_2().children(controls)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(format!("{} ms", view.elapsed_ms)),
            );

        let mut sections: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.error {
            sections.push(self.render_error_banner(error, cx));
        }
        sections.push(summary_bar.into_any_element());

        if let Some(row_index) = self.pending_row_delete {
            sections.push(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .bg(theme::tint(theme::danger(), 0.12))
                    .border_b_1()
                    .border_color(theme::tint(theme::danger(), 0.35))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::danger())
                            .child(match language {
                                crate::i18n::Language::Zh => {
                                    format!("确认删除第 {} 行？此操作不可撤销。", row_index + 1)
                                }
                                crate::i18n::Language::En => {
                                    format!("Delete row {}? This cannot be undone.", row_index + 1)
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                tiny_button("confirm-delete-row", tr(language, "Delete", "删除"))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.confirm_delete_row(cx)),
                                    ),
                            )
                            .child(
                                tiny_button("cancel-delete-row", tr(language, "Cancel", "取消"))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.cancel_delete_row(cx)),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if !view.has_grid {
            sections.push(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(tr(
                        language,
                        "Statement executed successfully.",
                        "语句执行成功。",
                    ))
                    .into_any_element(),
            );
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(sections)
                .into_any_element();
        }

        let action_width = if editable { 34.0 } else { 0.0 };
        let total_width: f32 = view.widths.iter().sum::<f32>().max(240.0) + action_width;

        let mut header_children: Vec<AnyElement> = Vec::new();
        if editable {
            header_children.push(
                div()
                    .w(px(action_width))
                    .h_full()
                    .flex_none()
                    .border_r_1()
                    .border_color(theme::grid_line())
                    .into_any_element(),
            );
        }
        for (index, column) in view.columns.iter().enumerate() {
            let width = view.widths.get(index).copied().unwrap_or(120.0);
            header_children.push(
                div()
                    .w(px(width))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .px_3()
                    .border_r_1()
                    .border_color(theme::grid_line())
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(column.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::faint())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(column.type_name.to_ascii_lowercase()),
                    )
                    .into_any_element(),
            );
        }
        let header = div()
            .flex()
            .flex_none()
            .w(px(total_width))
            .h(px(40.))
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .children(header_children);

        let mut grid = div().flex().flex_col().w(px(total_width)).child(header);

        if view.rows.is_empty() {
            grid = grid.child(
                div()
                    .w_full()
                    .py_6()
                    .flex()
                    .justify_center()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(tr(language, "0 rows returned.", "返回 0 行。")),
            );
        } else {
            let rows: Vec<AnyElement> = view
                .rows
                .iter()
                .take(MAX_DISPLAY_ROWS)
                .enumerate()
                .map(|(index, row)| self.render_grid_row(index, row, view, editable, cx))
                .collect();
            grid = grid.children(rows);
        }

        sections.push(
            div()
                .id("results-scroll")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .child(grid)
                .into_any_element(),
        );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(sections)
            .into_any_element()
    }

    fn render_grid_row(
        &self,
        row_index: usize,
        row: &[Cell],
        view: &ResultView,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pending_delete = self.pending_row_delete == Some(row_index);
        let editing_row = self
            .cell_edit
            .as_ref()
            .is_some_and(|edit| edit.row == row_index);
        let background: Hsla = if pending_delete {
            theme::tint(theme::danger(), 0.08)
        } else if editing_row {
            Hsla::from(theme::panel_alt())
        } else if row_index % 2 == 1 {
            Hsla::from(theme::panel())
        } else {
            Hsla::from(theme::bg())
        };

        let mut children: Vec<AnyElement> = Vec::new();
        if editable {
            children.push(
                div()
                    .w(px(34.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_b_1()
                    .border_r_1()
                    .border_color(theme::grid_line())
                    .child(
                        div()
                            .id(format!("delete-row-{row_index}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded_sm()
                            .text_xs()
                            .text_color(theme::faint())
                            .cursor_pointer()
                            .hover(|style| {
                                style
                                    .bg(theme::tint(theme::danger(), 0.18))
                                    .text_color(theme::danger())
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.request_delete_row(row_index, cx);
                            }))
                            .child("×"),
                    )
                    .into_any_element(),
            );
        }

        for (col_index, column) in view.columns.iter().enumerate() {
            let width = view.widths.get(col_index).copied().unwrap_or(120.0);
            let is_editing = self
                .cell_edit
                .as_ref()
                .is_some_and(|edit| edit.row == row_index && edit.col == col_index);
            let cell = row.get(col_index);

            if is_editing {
                children.push(
                    div()
                        .w(px(width))
                        .h_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .px_2()
                        .border_b_1()
                        .border_r_1()
                        .border_color(theme::accent())
                        .bg(theme::bg())
                        .overflow_hidden()
                        .child(div().flex_1().min_w_0().child(self.cell_editor.clone()))
                        .into_any_element(),
                );
                continue;
            }

            let (text, color, align_end) = match cell {
                Some(cell) => (
                    cell.text.clone(),
                    cell_color(&cell.kind),
                    matches!(cell.kind, CellKind::Number),
                ),
                None => (String::new(), theme::text(), false),
            };

            let cell_editable = editable
                && cell
                    .is_some_and(|cell| cell.kind != CellKind::Binary && !cell.text.ends_with('…'))
                && self
                    .table_edit
                    .as_ref()
                    .is_some_and(|context| context.column(&column.name).is_some());

            let inner = div()
                .font_family(theme::MONO_FONT)
                .text_size(px(12.))
                .text_color(color)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text);

            if cell_editable {
                children.push(
                    div()
                        .id(format!("cell-{row_index}-{col_index}"))
                        .w(px(width))
                        .h_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .when(align_end, |element| element.justify_end())
                        .px_3()
                        .border_b_1()
                        .border_r_1()
                        .border_color(theme::grid_line())
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::panel_hover()))
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                if event.click_count() >= 2 {
                                    this.start_cell_edit(row_index, col_index, window, cx);
                                }
                            }),
                        )
                        .child(inner)
                        .into_any_element(),
                );
            } else {
                children.push(
                    div()
                        .w(px(width))
                        .h_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .when(align_end, |element| element.justify_end())
                        .px_3()
                        .border_b_1()
                        .border_r_1()
                        .border_color(theme::grid_line())
                        .overflow_hidden()
                        .child(inner)
                        .into_any_element(),
                );
            }
        }

        div()
            .flex()
            .flex_none()
            .h(px(26.))
            .w_full()
            .bg(background)
            .hover(|style| style.bg(theme::panel_alt()))
            .children(children)
            .into_any_element()
    }
}
