use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::db::redis::RedisValueView;
use crate::i18n::tr;
use crate::theme;

use super::widgets::*;
use super::{DbHub, RedisNewKeyState, RedisSelection};

impl DbHub {
    pub(crate) fn render_redis_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let language = self.language;
        let mut top: Vec<AnyElement> = Vec::new();
        if let Some(form) = &self.redis_new_key {
            top.push(self.render_redis_new_key_form(form, cx));
        }
        if let Some(error) = &self.redis_state.error {
            top.push(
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
                            .child(error.clone()),
                    )
                    .child(
                        div()
                            .id("dismiss-redis-error")
                            .px_1()
                            .rounded_sm()
                            .text_xs()
                            .text_color(theme::danger())
                            .cursor_pointer()
                            .hover(|style| style.bg(theme::tint(theme::danger(), 0.2)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.redis_state.error = None;
                                cx.notify();
                            }))
                            .child("×"),
                    )
                    .into_any_element(),
            );
        }

        let content: AnyElement = if self.redis_state.loading_value {
            render_message(
                tr(language, "Loading key…", "正在加载键…"),
                tr(
                    language,
                    "Waiting for the Redis server to respond.",
                    "正在等待 Redis 服务器返回数据。",
                ),
            )
        } else if let Some(selection) = &self.redis_state.selected {
            self.render_redis_selection(selection, cx)
        } else if self.redis_state.keys.is_empty() && !self.redis_state.keys_loading {
            render_message(
                tr(language, "No keys in this database", "当前数据库中没有键"),
                tr(
                    language,
                    "Create a key, or switch to another Redis database.",
                    "可以新建一个键，或切换到其他 Redis 数据库。",
                ),
            )
        } else {
            render_message(
                tr(language, "Select a key", "选择一个键"),
                tr(
                    language,
                    "Choose a key from the sidebar to view or edit it, or create a new one.",
                    "从左侧选择一个键查看或编辑，也可以新建键。",
                ),
            )
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(theme::bg())
            .children(top)
            .child(content)
    }

    fn render_redis_new_key_form(
        &self,
        form: &RedisNewKeyState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let language = self.language;
        let saving = form.saving;
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_3()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().font_weight(FontWeight::BOLD).child(tr(
                        language,
                        "New string key",
                        "新建字符串键",
                    )))
                    .child(
                        tiny_button("cancel-new-key-x", "×")
                            .on_click(cx.listener(|this, _, _, cx| this.close_redis_new_key(cx))),
                    ),
            )
            .child(field(tr(language, "Key name", "键名"), &form.key, ""))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child(tr(language, "Value", "值")),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(theme::bg())
                            .border_1()
                            .border_color(theme::border())
                            .child(form.value.clone()),
                    ),
            )
            .when_some(form.error.clone(), |element, error| {
                element.child(
                    div()
                        .text_xs()
                        .text_color(theme::danger())
                        .whitespace_normal()
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        primary_button(
                            "save-new-key",
                            if saving {
                                tr(language, "Saving…", "保存中…")
                            } else {
                                tr(language, "Save", "保存")
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_redis_new_key(cx))),
                    )
                    .child(
                        ghost_button("cancel-new-key", tr(language, "Cancel", "取消"))
                            .on_click(cx.listener(|this, _, _, cx| this.close_redis_new_key(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_redis_selection(
        &self,
        selection: &RedisSelection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let language = self.language;
        let saving = self.redis_state.saving;
        let pending_delete = self.redis_state.pending_delete;
        let is_string = selection.kind == "string";
        let ttl_text = match selection.ttl {
            -1 => tr(language, "no expiry", "永不过期").to_string(),
            -2 => tr(language, "key does not exist", "键不存在").to_string(),
            seconds => match language {
                crate::i18n::Language::Zh => format!("TTL {seconds} 秒"),
                crate::i18n::Language::En => format!("TTL {seconds}s"),
            },
        };

        let mut buttons: Vec<AnyElement> = Vec::new();
        if is_string {
            buttons.push(
                primary_button(
                    "save-redis-value",
                    if saving {
                        tr(language, "Saving…", "保存中…")
                    } else {
                        tr(language, "Save Value", "保存值")
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.save_redis_value(cx)))
                .into_any_element(),
            );
        }
        buttons.push(
            ghost_button("refresh-redis-key", tr(language, "Refresh", "刷新"))
                .on_click(cx.listener(|this, _, _, cx| this.refresh_selected_redis_key(cx)))
                .into_any_element(),
        );
        buttons.push(
            ghost_button("delete-redis-key", tr(language, "Delete", "删除"))
                .on_click(cx.listener(|this, _, _, cx| this.request_delete_redis_key(cx)))
                .into_any_element(),
        );

        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_3()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .rounded_sm()
                            .bg(theme::tint(theme::redis_color(), 0.16))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::redis_color())
                            .child(selection.kind.to_ascii_uppercase()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .font_family(theme::MONO_FONT)
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(selection.key.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme::faint())
                            .child(ttl_text),
                    ),
            )
            .child(div().flex().items_center().gap_2().children(buttons));

        let mut sections: Vec<AnyElement> = vec![header.into_any_element()];

        if pending_delete {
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
                                    format!("确认删除键 {}？此操作不可撤销。", selection.key)
                                }
                                crate::i18n::Language::En => {
                                    format!("Delete key {}? This cannot be undone.", selection.key)
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                tiny_button(
                                    "confirm-delete-redis-key",
                                    tr(language, "Delete", "删除"),
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.confirm_delete_redis_key(cx)),
                                ),
                            )
                            .child(
                                tiny_button(
                                    "cancel-delete-redis-key",
                                    tr(language, "Cancel", "取消"),
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_delete_redis_key(cx)),
                                ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if is_string {
            let hint = tr(
                language,
                "String value (multi-line). Press Save Value to write it back.",
                "字符串值（支持多行），点击“保存值”写回 Redis。",
            );
            sections.push(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .child(div().text_xs().text_color(theme::faint()).child(hint))
                    .child(
                        div()
                            .id("redis-value-scroll")
                            .flex_1()
                            .min_h_0()
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(theme::panel())
                            .border_1()
                            .border_color(theme::border())
                            .child(self.redis_editor.clone()),
                    )
                    .into_any_element(),
            );
        } else {
            sections.push(self.render_redis_preview(selection));
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(sections)
            .into_any_element()
    }

    fn render_redis_preview(&self, selection: &RedisSelection) -> AnyElement {
        let language = self.language;
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut headers: Option<(&'static str, &'static str)> = None;

        match &selection.value {
            RedisValueView::String(value) => {
                rows.push(preview_row("", value, None));
            }
            RedisValueView::List(items) => {
                for (index, item) in items.iter().enumerate() {
                    rows.push(preview_row(&index.to_string(), item, None));
                }
            }
            RedisValueView::Set(items) => {
                for item in items {
                    rows.push(preview_row("", item, None));
                }
            }
            RedisValueView::Hash(pairs) => {
                headers = Some((tr(language, "Field", "字段"), tr(language, "Value", "值")));
                for (field, value) in pairs {
                    rows.push(preview_pair_row(field, value));
                }
            }
            RedisValueView::ZSet(pairs) => {
                headers = Some((
                    tr(language, "Member", "成员"),
                    tr(language, "Score", "分值"),
                ));
                for (member, score) in pairs {
                    rows.push(preview_pair_row(member, score));
                }
            }
            RedisValueView::Other(kind) => {
                rows.push(
                    div()
                        .px_4()
                        .py_4()
                        .text_sm()
                        .text_color(theme::muted())
                        .child(match language {
                            crate::i18n::Language::Zh => {
                                format!("暂不支持预览该类型：{kind}")
                            }
                            crate::i18n::Language::En => {
                                format!("Preview is not supported for type: {kind}")
                            }
                        })
                        .into_any_element(),
                );
            }
        }

        let mut children: Vec<AnyElement> = Vec::new();
        if let Some((left, right)) = headers {
            children.push(
                div()
                    .flex_none()
                    .flex()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(theme::border())
                    .bg(theme::panel())
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::muted())
                            .child(left),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::muted())
                            .child(right),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            children.push(render_message(
                tr(language, "Empty", "空"),
                tr(language, "This key has no elements.", "该键没有任何元素。"),
            ));
        } else {
            children.push(
                div()
                    .id("redis-preview-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .children(rows)
                    .into_any_element(),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(children)
            .into_any_element()
    }
}

fn preview_row(index: &str, value: &str, _extra: Option<&str>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py(px(5.))
        .border_b_1()
        .border_color(theme::grid_line())
        .child(
            div()
                .flex_none()
                .w(px(44.))
                .text_xs()
                .text_color(theme::faint())
                .child(index.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::MONO_FONT)
                .text_xs()
                .text_color(theme::text())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(value.to_string()),
        )
        .into_any_element()
}

fn preview_pair_row(left: &str, right: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py(px(5.))
        .border_b_1()
        .border_color(theme::grid_line())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::MONO_FONT)
                .text_xs()
                .text_color(theme::text())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(left.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::MONO_FONT)
                .text_xs()
                .text_color(theme::muted())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(right.to_string()),
        )
        .into_any_element()
}
