use gpui::{AnyElement, App, Context, ElementId, FontWeight, Hsla, div, prelude::*, px, rgba};

use crate::db::{ConnectionConfig, Engine};
use crate::editor::TextInput;
use crate::i18n::{Language, tr};
use crate::theme;

use super::widgets::*;
use super::{ConnectionDialog, DbHub};

pub(crate) fn dialog_database_placeholder(engine: Engine, language: Language) -> &'static str {
    match engine {
        Engine::Sqlite => tr(
            language,
            "/path/to/database.sqlite",
            "例如 /home/user/data.sqlite",
        ),
        Engine::Postgres => "postgres",
        Engine::MySql => tr(language, "database name", "数据库名"),
        Engine::Redis => "0",
    }
}

pub(crate) fn new_connection_dialog(
    connections: &[ConnectionConfig],
    editing: Option<usize>,
    requested_engine: Engine,
    language: Language,
    cx: &mut Context<DbHub>,
) -> ConnectionDialog {
    let config = editing
        .and_then(|index| connections.get(index).cloned())
        .unwrap_or_else(|| ConnectionConfig::new(requested_engine));
    let engine = config.engine;
    let port_text = if config.port == 0 {
        String::new()
    } else {
        config.port.to_string()
    };

    let name_text = config.name.clone();
    let name_placeholder = tr(language, "e.g. Local database", "例如：本地数据库");
    let name = cx.new(move |cx| TextInput::field(cx, name_placeholder, name_text));

    let host_text = config.host.clone();
    let host = cx.new(move |cx| TextInput::field(cx, "localhost", host_text));

    let port_hint = engine.default_port().to_string();
    let port = cx.new(move |cx| TextInput::field(cx, port_hint, port_text));

    let username_text = config.username.clone();
    let username_placeholder = tr(language, "username (optional)", "用户名（可选）");
    let username = cx.new(move |cx| TextInput::field(cx, username_placeholder, username_text));

    let password_text = config.password.clone();
    let password_placeholder = tr(language, "password", "密码");
    let password = cx.new(move |cx| TextInput::password(cx, password_placeholder, password_text));

    let database_text = config.database.clone();
    let database_placeholder_text = dialog_database_placeholder(engine, language);
    let database = cx.new(move |cx| TextInput::field(cx, database_placeholder_text, database_text));

    ConnectionDialog {
        editing,
        engine,
        name,
        host,
        port,
        username,
        password,
        database,
        error: None,
        test_result: None,
        testing: false,
    }
}

pub(crate) fn read_dialog_config(dialog: &ConnectionDialog, cx: &App) -> ConnectionConfig {
    let port_text = dialog.port.read(cx).text().trim().to_string();
    let port = port_text
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or_else(|| dialog.engine.default_port());

    ConnectionConfig {
        name: dialog.name.read(cx).text().trim().to_string(),
        engine: dialog.engine,
        database: dialog.database.read(cx).text().trim().to_string(),
        host: dialog.host.read(cx).text().trim().to_string(),
        port,
        username: dialog.username.read(cx).text().trim().to_string(),
        password: dialog.password.read(cx).text().to_string(),
    }
}

impl DbHub {
    pub(crate) fn render_dialog(
        &self,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(dialog) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let engine = dialog.engine;
        let editing = dialog.editing;
        let language = self.language;
        let title = if editing.is_some() {
            tr(language, "Edit Connection", "编辑连接")
        } else {
            tr(language, "New Connection", "新建连接")
        };

        let mut form = div().flex().flex_col().gap_3().px_5().py_4();
        form = form.child(field(
            tr(language, "Connection Name", "连接名称"),
            &dialog.name,
            tr(
                language,
                "A label shown in the sidebar",
                "显示在侧边栏中的名称",
            ),
        ));

        form = form.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::muted())
                        .child(tr(language, "Database Engine", "数据库类型")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .children(Engine::ALL.iter().map(|&option| {
                            let selected = option == engine;
                            let color = Hsla::from(theme::engine_color(option));
                            div()
                                .id(ElementId::named_usize("engine-option", option as usize))
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .py_2()
                                .px_1()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected {
                                    color
                                } else {
                                    Hsla::from(theme::border())
                                })
                                .bg(if selected {
                                    color.opacity(0.14)
                                } else {
                                    Hsla::from(theme::panel_alt())
                                })
                                .text_color(if selected {
                                    color
                                } else {
                                    Hsla::from(theme::muted())
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|style| style.border_color(color))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    this.set_dialog_engine(option, cx)
                                }))
                                .child(div().size(px(7.)).rounded_full().bg(color))
                                .child(option.label())
                        })),
                ),
        );

        if engine == Engine::Sqlite {
            form = form.child(field(
                tr(language, "Database File", "数据库文件"),
                &dialog.database,
                tr(
                    language,
                    "Path to an existing .sqlite / .db file (created if missing)",
                    "已存在的 .sqlite / .db 文件路径（不存在时会自动创建）",
                ),
            ));
        } else {
            let port_hint = engine.default_port().to_string();
            form = form.child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().child(field(
                        tr(language, "Host", "主机"),
                        &dialog.host,
                        "localhost",
                    )))
                    .child(div().w(px(110.)).child(field(
                        tr(language, "Port", "端口"),
                        &dialog.port,
                        &port_hint,
                    ))),
            );
            let database_label = if engine == Engine::Redis {
                tr(language, "Database Index", "数据库编号")
            } else {
                tr(language, "Database", "数据库")
            };
            let database_hint = if engine == Engine::Redis {
                tr(
                    language,
                    "Redis DB index (0-15 by default)",
                    "Redis 数据库编号（默认 0-15）",
                )
            } else {
                dialog_database_placeholder(engine, language)
            };
            form = form.child(field(database_label, &dialog.database, database_hint));
            let username_hint = if engine == Engine::Redis {
                tr(language, "optional ACL username", "可选的 ACL 用户名")
            } else {
                tr(language, "username", "用户名")
            };
            form = form.child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().child(field(
                        tr(language, "Username", "用户名"),
                        &dialog.username,
                        username_hint,
                    )))
                    .child(div().flex_1().child(field(
                        tr(language, "Password", "密码"),
                        &dialog.password,
                        tr(language, "password", "密码"),
                    ))),
            );
        }

        if let Some(error) = &dialog.error {
            form = form.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme::tint(theme::danger(), 0.12))
                    .border_1()
                    .border_color(theme::tint(theme::danger(), 0.4))
                    .text_xs()
                    .text_color(theme::danger())
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }

        if let Some(result) = &dialog.test_result {
            let (background, border, text_color, message) = match result {
                Ok(message) => (
                    theme::tint(theme::success(), 0.12),
                    theme::tint(theme::success(), 0.4),
                    theme::success(),
                    message.clone(),
                ),
                Err(message) => (
                    theme::tint(theme::danger(), 0.12),
                    theme::tint(theme::danger(), 0.4),
                    theme::danger(),
                    message.clone(),
                ),
            };
            form = form.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(background)
                    .border_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(text_color)
                    .whitespace_normal()
                    .child(message),
            );
        }

        let testing = dialog.testing;
        let footer_note = if engine == Engine::Sqlite {
            tr(
                language,
                "Connections are stored in ~/.config/dbhub/connections.json",
                "连接保存在 ~/.config/dbhub/connections.json",
            )
        } else {
            tr(
                language,
                "Credentials are stored locally in ~/.config/dbhub/connections.json",
                "凭据保存在本地 ~/.config/dbhub/connections.json",
            )
        };

        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::faint())
                    .child(footer_note),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ghost_button("cancel-dialog", tr(language, "Cancel", "取消")).on_click(
                            cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                        ),
                    )
                    .child(
                        ghost_button(
                            "test-dialog",
                            if testing {
                                tr(language, "Testing…", "测试中…")
                            } else {
                                tr(language, "Test Connection", "测试连接")
                            },
                        )
                        .on_click(cx.listener(|this, _, _window, cx| this.test_connection(cx))),
                    )
                    .child(
                        primary_button("save-dialog", tr(language, "Save", "保存")).on_click(
                            cx.listener(|this, _, window, cx| this.save_dialog(window, cx)),
                        ),
                    ),
            );

        div()
            .id("dialog-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x05070dd0))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .id("dialog-card")
                    .w(px(640.))
                    .max_h(px(780.))
                    .rounded_lg()
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_5()
                            .py(px(14.))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child(title))
                            .child(
                                div()
                                    .id("close-dialog-x")
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_color(theme::muted())
                                    .hover(|style| {
                                        style.bg(theme::panel_hover()).text_color(theme::text())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_dialog(window, cx)
                                    }))
                                    .child("×"),
                            ),
                    )
                    .child(form)
                    .child(footer),
            )
            .into_any_element()
    }
}
