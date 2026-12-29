//! Query result export dialog.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use kestrel_core::export::InsertLayout;
use kestrel_core::{CoreResult, Dialect, ParsedTable, TabularResult};

use super::{ExportFormat, SqlPanel, default_export_dir, write_export};
use crate::icons::Lucide;
use crate::runtime;

const PREVIEW_ROWS: usize = 5;

fn encode_result(
    result: &TabularResult,
    format: ExportFormat,
    dialect: Dialect,
    target: &ParsedTable,
) -> CoreResult<Vec<u8>> {
    let mut bytes = Vec::new();
    super::write_export_data(&mut bytes, format, result, dialect, Some(target), false)?;
    Ok(bytes)
}

impl SqlPanel {
    pub(super) fn render_export_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let result = self.last_result.clone();
        let view = self
            .active_result_tab_id
            .and_then(|id| self.result_tabs.iter().find(|tab| tab.id == id))
            .map(|tab| &tab.view)
            .filter(|view| {
                self.last_result
                    .as_ref()
                    .is_some_and(|result| Arc::ptr_eq(&view.result, result))
            });
        let dialect = view.map_or_else(|| self.dialect(), |view| view.dialect);
        let target = view
            .and_then(|view| view.source.as_ref())
            .filter(|source| source.plain_projection)
            .map(|source| source.table.clone());
        let pending_edits = self.table.pending_edit_count(cx) > 0;
        Button::new("sql-export")
            .ghost()
            .xsmall()
            .icon(Lucide::Download)
            .label("Export")
            .tooltip("Review, copy or save the loaded result")
            .disabled(
                result
                    .as_ref()
                    .is_none_or(|result| result.columns.is_empty()),
            )
            .on_click(cx.listener(move |_, _, window, cx| {
                let Some(result) = result.clone() else {
                    return;
                };
                let panel = cx.weak_entity();
                let view = cx.new(|cx| {
                    ExportDialog::new(
                        panel,
                        result,
                        dialect,
                        target.clone(),
                        pending_edits,
                        window,
                        cx,
                    )
                });
                let child = view.clone();
                let id = window.open_dialog(cx, move |dialog, _, _| {
                    dialog
                        .title("Export query result")
                        .w(px(720.))
                        .child(child.clone())
                });
                view.update(cx, |this, _| this.dialog_id = Some(id));
            }))
            .into_any_element()
    }
}

struct ExportDialog {
    panel: WeakEntity<SqlPanel>,
    working: bool,
    result: Arc<TabularResult>,
    dialect: Dialect,
    format: ExportFormat,
    table: Entity<InputState>,
    schema: Entity<InputState>,
    status: Option<String>,
    pending_edits: bool,
    _subscriptions: Vec<Subscription>,
    dialog_id: Option<DialogId>,
}

impl ExportDialog {
    fn new(
        panel: WeakEntity<SqlPanel>,
        result: Arc<TabularResult>,
        dialect: Dialect,
        source: Option<ParsedTable>,
        pending_edits: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let schema = source
            .as_ref()
            .and_then(|table| table.schema.clone())
            .unwrap_or_default();
        let table = source
            .as_ref()
            .map(|table| table.table.clone())
            .unwrap_or_default();
        let table = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Table name")
                .default_value(table)
        });
        let schema = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Schema (optional)")
                .default_value(schema)
        });
        let table_subscription =
            cx.subscribe_in(&table, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.status = None;
                    cx.notify();
                }
            });
        let schema_subscription =
            cx.subscribe_in(&schema, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.status = None;
                    cx.notify();
                }
            });
        Self {
            panel,
            working: false,
            result,
            dialect,
            format: ExportFormat::Csv(b','),
            table,
            schema,
            status: None,
            pending_edits,
            _subscriptions: vec![table_subscription, schema_subscription],
            dialog_id: None,
        }
    }

    fn target(&self, cx: &App) -> ParsedTable {
        ParsedTable {
            database: None,
            schema: (self.dialect != Dialect::MySql)
                .then(|| self.schema.read(cx).value().trim().to_owned())
                .filter(|value| !value.is_empty()),
            table: self.table.read(cx).value().trim().to_owned(),
        }
    }

    fn preview(&self, cx: &App) -> String {
        use kestrel_core::CellValue;
        // A row limit alone cannot bound the cost of encoding a single BLOB.
        let mut budget = 32_768usize;
        for cell in self.result.rows.iter().take(PREVIEW_ROWS).flatten() {
            let size = match cell {
                CellValue::Text(s) | CellValue::Other(s) => s.len(),
                CellValue::Bytes(bytes) => bytes.len(),
                _ => 8,
            };
            let Some(left) = budget.checked_sub(size) else {
                return "Sample too large to preview. Export still includes the complete values."
                    .into();
            };
            budget = left;
        }
        let preview = TabularResult {
            columns: self.result.columns.clone(),
            rows: self
                .result
                .rows
                .iter()
                .take(PREVIEW_ROWS)
                .cloned()
                .collect(),
            rows_affected: self.result.rows_affected,
            truncated: self.result.truncated || self.result.rows.len() > PREVIEW_ROWS,
            editability: self.result.editability.clone(),
        };
        match encode_result(&preview, self.format, self.dialect, &self.target(cx)) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).chars().take(8000).collect(),
            Err(error) => format!("Preview unavailable: {error}"),
        }
    }

    fn export_snapshot(&self, cx: &App) -> (ExportFormat, Dialect, ParsedTable) {
        (self.format, self.dialect, self.target(cx))
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (format, dialect, target) = self.export_snapshot(cx);
        let result = self.result.clone();
        let receiver = cx.prompt_for_new_path(&default_export_dir(), Some(format.file_name()));
        cx.spawn(async move |this, cx| {
            let path = match receiver.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = Some(format!("Could not open file picker: {error}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let destination = path.display().to_string();
            let task = this.update(cx, |_, cx| {
                runtime::spawn_blocking_io(cx, move || {
                    write_export(&path, format, &result, dialect, Some(&target))
                })
            });
            let Ok(task) = task else {
                return;
            };
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.status = Some(match outcome {
                    Ok(()) => format!(
                        "Saved {} loaded rows to {destination}",
                        this.result.rows.len()
                    ),
                    Err(error) => format!("Save failed: {error}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn prepare_text(&mut self, review: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.working = true;
        self.status = Some("Preparing results…".into());
        cx.notify();
        let result = self.result.clone();
        let (format, dialect, target) = self.export_snapshot(cx);
        let task = runtime::spawn_blocking_io(cx, move || {
            encode_result(&result, format, dialect, &target)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = false;
                match outcome {
                    Ok(bytes) => {
                        let text = String::from_utf8(bytes).expect("result formatters emit UTF-8");
                        if review {
                            this.close(window, cx);
                            let _ = this.panel.update(cx, |_, cx| {
                                cx.emit(super::SqlPanelEvent::ReviewExport(text, dialect))
                            });
                        } else {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            this.status = Some("Copied the loaded result".into());
                        }
                    }
                    Err(error) => this.status = Some(format!("Export failed: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog_id {
            Some(id) => window.close_dialog_by_id(id, cx),
            None => window.close_dialog(cx),
        }
    }
}

impl Render for ExportDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = self.result.rows.len();
        let count = if self.result.truncated {
            format!("{rows} loaded rows · query limit reached")
        } else {
            format!("{rows} rows")
        };
        let invalid_target =
            matches!(self.format, ExportFormat::Sql(_)) && self.target(cx).table.is_empty();
        let preview = if invalid_target {
            "Enter a destination table.".to_string()
        } else {
            self.preview(cx)
        };
        let preview_label = if self.result.rows.len() > PREVIEW_ROWS {
            format!("Preview · first {PREVIEW_ROWS} rows")
        } else {
            "Preview".into()
        };
        let mut body = v_flex().w_full().min_w_0().gap_3().child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(count),
        );
        if self.pending_edits {
            body = body.child(div().text_xs().text_color(theme.warning).child("Pending grid edits are not included. Submit them before exporting to include changes."));
        }
        let mut choices = h_flex().gap_1();
        for (id, label, format) in [
            ("csv", "CSV", ExportFormat::Csv(b',')),
            ("json", "JSON", ExportFormat::Json),
            (
                "multi",
                "SQL · Multi-row",
                ExportFormat::Sql(InsertLayout::MultiRow),
            ),
            (
                "single",
                "SQL · Per row",
                ExportFormat::Sql(InsertLayout::PerRow),
            ),
        ] {
            let selected = self.format == format
                || matches!(
                    (self.format, format),
                    (ExportFormat::Csv(_), ExportFormat::Csv(_))
                );
            choices = choices.child(
                Button::new(id)
                    .small()
                    .ghost()
                    .selected(selected)
                    .disabled(self.working)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.format = format;
                        this.status = None;
                        cx.notify();
                    })),
            );
        }
        body = body.child(choices);
        if let ExportFormat::Csv(current) = self.format {
            let mut row = h_flex().gap_1().child(div().text_xs().child("Delimiter"));
            for (label, delimiter) in [("Comma", b','), ("Semicolon", b';'), ("Tab", b'\t')] {
                row = row.child(
                    Button::new(label)
                        .xsmall()
                        .ghost()
                        .selected(current == delimiter)
                        .disabled(self.working)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.format = ExportFormat::Csv(delimiter);
                            this.status = None;
                            cx.notify();
                        })),
                );
            }
            body = body.child(row);
        }
        if matches!(self.format, ExportFormat::Sql(_)) {
            body = body.child(
                h_flex()
                    .gap_2()
                    .when(self.dialect != Dialect::MySql, |row| {
                        row.child(
                            div().flex_1().child(
                                Input::new(&self.schema)
                                    .disabled(self.working)
                                    .small()
                                    .w_full(),
                            ),
                        )
                    })
                    .child(
                        div().flex_1().child(
                            Input::new(&self.table)
                                .disabled(self.working)
                                .small()
                                .w_full(),
                        ),
                    ),
            );
        }
        body = body
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(preview_label),
            )
            .child(
                div()
                    .id("result-export-preview")
                    .w_full()
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .overflow_x_scroll()
                    .p_3()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary.opacity(0.35))
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(preview),
            );
        if let Some(status) = &self.status {
            body = body.child(div().text_xs().child(status.clone()));
        }
        body.child(
            DialogFooter::new()
                .child(
                    Button::new("export-dialog-cancel")
                        .label("Close")
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .when(matches!(self.format, ExportFormat::Sql(_)), |footer| {
                    footer.child(
                        Button::new("export-review")
                            .label("Review script…")
                            .disabled(invalid_target || self.working || self.result.rows.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prepare_text(true, window, cx)
                            })),
                    )
                })
                .child(
                    Button::new("export-copy")
                        .ghost()
                        .label("Copy")
                        .disabled(invalid_target || self.working || self.result.columns.is_empty())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.prepare_text(false, window, cx)),
                        ),
                )
                .child(
                    Button::new("export-save")
                        .primary()
                        .label("Save to file…")
                        .disabled(invalid_target || self.working || self.result.columns.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Dialect, ExportFormat, InsertLayout, ParsedTable, TabularResult, encode_result,
        write_export,
    };
    use kestrel_core::{CellValue, ColumnMeta};

    #[test]
    fn preview_and_saved_export_use_identical_formatters() {
        let result = TabularResult::new(
            vec![ColumnMeta::new("name")],
            vec![vec![CellValue::text("O'Reilly")]],
        );
        let target = ParsedTable {
            database: None,
            schema: Some("public".into()),
            table: "people".into(),
        };
        for format in [
            ExportFormat::Csv(b','),
            ExportFormat::Json,
            ExportFormat::Sql(InsertLayout::MultiRow),
            ExportFormat::Sql(InsertLayout::PerRow),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join(format.file_name());
            write_export(&path, format, &result, Dialect::Postgres, Some(&target)).unwrap();
            let saved = std::fs::read(path).unwrap();
            let clipboard = encode_result(&result, format, Dialect::Postgres, &target).unwrap();
            assert_eq!(
                clipboard,
                saved.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&saved)
            );
        }
    }
}
