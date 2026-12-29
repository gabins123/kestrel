//! Review an SQL script and its destination before opening a separate console.
use super::*;
use crate::connections::ConnectionStatus;

use gpui_kit::component::Disableable as _;
use std::path::Path;

type Target = (Uuid, Option<String>);

impl WorkspaceView {
    pub(super) fn pick_script(
        &self,
        id: Uuid,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Review SQL script".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| this.project_error(error.to_string(), cx));
                    return;
                }
                _ => None,
            };
            let Some(path) = path else { return };
            let name = path.display().to_string();
            let read = cx.background_executor().spawn(async move {
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
                {
                    anyhow::bail!("Choose a UTF-8 .sql file.");
                }
                Ok::<_, anyhow::Error>(std::fs::read_to_string(path)?)
            });
            let sql = read.await;
            let _ = this.update_in(cx, |this, window, cx| match sql {
                Ok(sql) => this.review_script(name, sql, Some((id, database)), None, window, cx),
                Err(err) => this.project_error(format!("Cannot read {name}. {err}"), cx),
            });
        })
        .detach();
    }

    pub(super) fn review_project_script(
        &self,
        root: &Path,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let open = self
            .consoles
            .iter()
            .map(|e| e.value.panel.read(cx))
            .find(|panel| panel.file.as_ref().is_some_and(|file| file.path == path));
        let (text, target) = if let Some(panel) = open {
            (
                panel.file_text(cx),
                Some((
                    panel.profile().id,
                    panel.active_database().map(str::to_owned),
                )),
            )
        } else {
            let project = &self.projects.current;
            (
                project_files::read(root, &path)?,
                project
                    .targets
                    .get(&path)
                    .cloned()
                    .or_else(|| project.selected.map(|id| (id, None))),
            )
        };
        self.review_script(path.display().to_string(), text, target, None, window, cx);
        Ok(())
    }

    pub(super) fn review_script(
        &self,
        name: String,
        mut sql: String,
        target: Option<Target>,
        dialect: Option<kestrel_core::Dialect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sql.starts_with('\u{feff}') {
            sql.remove(0);
        }
        if sql.trim().is_empty() || sql.contains('\0') {
            self.project_error("Choose a nonempty UTF-8 SQL script without null bytes.", cx);
            return;
        }
        let profiles: Vec<_> = self
            .profiles
            .read(cx)
            .profiles
            .iter()
            .filter(|profile| {
                is_sql_kind(profile.kind)
                    && self.has_registered_sql_provider(profile.id, cx)
                    && dialect.is_none_or(|dialect| {
                        matches!(
                            (profile.kind, dialect),
                            (ServiceKind::Postgres, kestrel_core::Dialect::Postgres)
                                | (ServiceKind::MySql, kestrel_core::Dialect::MySql)
                                | (ServiceKind::Mssql, kestrel_core::Dialect::TSql)
                        )
                    })
            })
            .cloned()
            .collect();
        if profiles.is_empty() {
            self.project_error(
                "Add a SQL data source to the project before running a script.",
                cx,
            );
            return;
        }
        let selected = target
            .as_ref()
            .and_then(|(id, _)| profiles.iter().position(|profile| profile.id == *id));
        let database = selected.and_then(|i| {
            target
                .and_then(|(_, db)| db)
                .or_else(|| profiles[i].database.clone())
        });
        let preview: String = sql.chars().take(8000).collect();
        let lines = sql.lines().count();
        let changes_context = sql.lines().any(|line| {
            let line = line.trim_start().to_ascii_lowercase();
            line.starts_with("use ")
                || line.starts_with("set search_path")
                || line.starts_with("set schema ")
                || line.starts_with("\\connect ")
        });
        let workspace = cx.weak_entity();
        let manager = self.connections.clone();
        let view = cx.new(|cx| {
            let subscription = cx.observe(&manager, |_, _, cx| cx.notify());
            ScriptReview {
                workspace,
                manager,
                profiles,
                selected,
                database,
                name,
                sql,
                preview,
                lines,
                changes_context,
                _subscription: subscription,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Run SQL Script")
                .w(px(720.))
                .child(view.clone())
        });
    }

    pub(super) fn open_reviewed_script(
        &mut self,
        profile: &ConnectionProfile,
        database: Option<String>,
        sql: String,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.profiles.read(cx).profile(profile.id) != Some(profile)
            || (run
                && target_status(self.connections.read(cx), profile.id, database.as_deref())
                    != ConnectionStatus::Ready)
        {
            self.project_error(
                "The target changed. Review the script again before running.",
                cx,
            );
            return;
        }
        let Some(panel) = self.open_new_console(profile.id, database, window, cx) else {
            self.project_error("The selected SQL provider is unavailable.", cx);
            return;
        };
        panel.update(cx, |panel, cx| {
            if run {
                panel.run_reviewed_script(sql, window, cx);
            } else {
                panel.set_editor_text(sql, window, cx);
            }
        });
        self.mark_session_dirty(cx);
    }
}

fn target_status(
    manager: &ConnectionManager,
    id: Uuid,
    database: Option<&str>,
) -> ConnectionStatus {
    match database {
        Some(db) => manager.database_status(id, db),
        None => manager.status(id),
    }
}

struct ScriptReview {
    workspace: WeakEntity<WorkspaceView>,
    manager: Entity<ConnectionManager>,
    profiles: Vec<ConnectionProfile>,
    selected: Option<usize>,
    database: Option<String>,
    name: String,
    sql: String,
    preview: String,
    lines: usize,
    changes_context: bool,
    _subscription: Subscription,
}

impl ScriptReview {
    fn submit(&self, run: bool, connect_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let profile = self.profiles[i].clone();
        let database = self.database.clone();
        if connect_only {
            let Ok(current) = self.workspace.update(cx, |this, cx| {
                this.profiles.read(cx).profile(profile.id) == Some(&profile)
            }) else {
                return;
            };
            if !current {
                window.close_dialog(cx);
                let _ = self.workspace.update(cx, |this, cx| {
                    this.project_error("The connection changed. Review the script again.", cx)
                });
                return;
            }
            self.manager.update(cx, |manager, cx| {
                if let Some(db) = database {
                    manager.ensure_database_connected(profile.id, db, cx);
                } else {
                    manager.ensure_connected(profile.id, cx);
                }
            });
            cx.notify();
            return;
        }
        let sql = self.sql.clone();
        let workspace = self.workspace.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |this, cx| {
                this.open_reviewed_script(&profile, database, sql, run, window, cx)
            });
        });
    }
}

impl Render for ScriptReview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.selected.map(|i| &self.profiles[i]);
        let status =
            active.map(|p| target_status(self.manager.read(cx), p.id, self.database.as_deref()));
        let source = active.map_or_else(|| "Choose a data source".to_string(), |p| p.name.clone());
        let databases = active
            .and_then(|p| self.manager.read(cx).catalog(p.id))
            .and_then(|catalog| catalog.databases().data())
            .cloned()
            .unwrap_or_default();
        let weak = cx.weak_entity();
        let sources = self
            .profiles
            .iter()
            .map(|p| format!("{} · {}", p.name, env_style::display_name(p.environment)))
            .collect::<Vec<_>>();
        let selected = self.selected;
        let target = h_flex().w_full().gap_2().child(
            Button::new("script-source")
                .small()
                .flex_1()
                .min_w_0()
                .truncate()
                .label(source)
                .icon(Lucide::Database)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                    for (i, name) in sources.iter().enumerate() {
                        let weak = weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(selected == Some(i))
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.selected = Some(i);
                                        this.database = this.profiles[i].database.clone();
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                }),
        );
        let weak = cx.weak_entity();
        let database = self.database.clone();
        let default_db = active.and_then(|p| p.database.clone());
        let target = target
            .child(
                Button::new("script-database")
                    .small()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .label(
                        database
                            .clone()
                            .unwrap_or_else(|| "Default database".into()),
                    )
                    .disabled(active.is_none())
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                        for db in std::iter::once(default_db.clone()).chain(
                            databases
                                .iter()
                                .filter(|d| Some(*d) != default_db.as_ref())
                                .cloned()
                                .map(Some),
                        ) {
                            let weak = weak.clone();
                            menu = menu.item(
                                PopupMenuItem::new(
                                    db.clone().unwrap_or_else(|| "Default database".into()),
                                )
                                .checked(db == database)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.database = db.clone();
                                        cx.notify();
                                    });
                                }),
                            );
                        }
                        menu
                    }),
            )
            .when_some(active, |row, p| row.child(env_style::tag(p.environment)));
        let can_run = active.is_some() && !matches!(status, Some(ConnectionStatus::Connecting));
        let connect_only = !matches!(status, Some(ConnectionStatus::Ready));
        let action = match status {
            Some(ConnectionStatus::Ready) => "Run script",
            Some(ConnectionStatus::Connecting) => "Connecting…",
            _ => "Connect",
        };
        v_flex().gap_3().w_full().min_w_0()
            .child(div().text_sm().truncate().font_semibold().child(self.name.clone()))
            .child(target)
            .when_some(active, |view,p| view.child(div().text_xs().text_color(theme.muted_foreground).child(format!("{}  ·  {}  ·  {} lines", p.port.map_or_else(|| p.host.clone(), |port| format!("{}:{port}", p.host)), if p.read_only { "Read-only" } else { "Writable" }, self.lines))))
            .when_some(status, |view,status| match status {
                ConnectionStatus::Failed(reason) => view.child(div().text_sm().text_color(theme.danger).child(reason)),
                _ => view,
            })
            .when(self.changes_context, |view| view.child(div().text_sm().text_color(theme.warning).child("This script may switch database or schema. Review its target statements before running.")))
            .child(div().text_xs().text_color(theme.muted_foreground).child("Script preview · Runs in a new console and stops on the first error. Earlier statements may already be committed."))
            .child(div().id("script-preview").w_full().h(px(220.)).p_2().bg(theme.secondary).rounded(theme.radius).overflow_y_scroll().overflow_x_scroll().font_family(theme.mono_font_family.clone()).text_xs()
                .child(self.preview.clone()))
            .when(self.preview.len() < self.sql.len(), |view| view.child(div().text_xs().text_color(theme.warning).child("Preview shortened. Open in editor to review the complete script.")))
            .child(h_flex().justify_end().gap_2()
                .child(Button::new("cancel-script").ghost().label("Cancel").on_click(|_,window,cx|window.close_dialog(cx)))
                .child(Button::new("edit-script").label("Open in editor").disabled(active.is_none()).on_click(cx.listener(|this,_,window,cx| this.submit(false, false, window,cx))))
                .child(Button::new("run-script").debug_selector(|| "script-action".to_string()).primary().label(action).disabled(!can_run).on_click(cx.listener(move |this,_,window,cx| this.submit(true, connect_only, window,cx)))))
    }
}
