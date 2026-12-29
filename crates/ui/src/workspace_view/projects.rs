//! Directory-backed SQL projects. Only user-authored files live under the chosen root.
use super::*;
use anyhow::{Result, anyhow, ensure};
use std::path::Path;

fn relocated(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let tail = path.strip_prefix(from).ok()?;
    Some(if tail.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(tail)
    })
}

impl SqlFile {
    fn relocate(&mut self, from: &Path, to: &Path) -> bool {
        let Some(path) = relocated(&self.path, from, to) else {
            return false;
        };
        self.path = path;
        true
    }
}

impl Project {
    pub(super) fn remember_target(&mut self, panel: &SqlPanel) {
        if let Some(file) = &panel.file {
            let id = panel.profile().id;
            let database = panel.active_database();
            if !self
                .targets
                .get(&file.path)
                .is_some_and(|(saved, db)| *saved == id && db.as_deref() == database)
            {
                self.targets
                    .insert(file.path.clone(), (id, database.map(str::to_owned)));
            }
        }
    }

    fn relocate_targets(&mut self, from: &Path, to: &Path) {
        let old = std::mem::take(&mut self.targets);
        for (path, target) in old {
            if let Some(new) = relocated(&path, from, to) {
                self.targets.insert(new, target);
            } else if !path.starts_with(to) {
                self.targets.insert(path, target);
            }
        }
    }
}

impl Projects {
    fn switch(&mut self, root: Option<PathBuf>, session: &mut WorkspaceSession) {
        let mut next = self
            .parked
            .iter()
            .position(|p| p.root == root)
            .map(|i| self.parked.remove(i))
            .unwrap_or_else(|| Project {
                root,
                ..Default::default()
            });
        self.current.tabs = std::mem::take(&mut session.tabs);
        self.current.active_tab = session.active_tab.take();
        session.tabs = std::mem::take(&mut next.tabs);
        session.active_tab = next.active_tab.take();
        self.parked
            .insert(0, std::mem::replace(&mut self.current, next));
        self.files_visible = true;
    }
}

impl WorkspaceView {
    pub(super) fn render_project_sidebar(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let files = self.projects.files_visible;
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_1()
                    .gap_1()
                    .child(
                        Button::new("database-sidebar")
                            .small()
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .icon(Lucide::Database)
                            .selected(!files)
                            .label("Database")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.projects.files_visible = false;
                                this.mark_session_dirty(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("sql-files-sidebar")
                            .small()
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .icon(Lucide::FileCode)
                            .selected(files)
                            .label("SQL Files")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_project_files(cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().w_full().child(if files {
                self.project_sidebar.clone().into_any_element()
            } else {
                self.explorer.clone().into_any_element()
            }))
    }

    fn show_project_files(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = false;
        self.projects.files_visible = true;
        self.sync_project_sidebar(cx);
        self.mark_session_dirty(cx);
        cx.notify();
    }

    pub(super) fn has_unsaved_file(&self, id: Uuid, cx: &App) -> bool {
        self.consoles
            .iter_connection(id)
            .any(|entry| entry.value.panel.read(cx).file_dirty(cx))
            || self
                .projects
                .parked
                .iter()
                .flat_map(|p| &p.tabs)
                .any(|tab| {
                    matches!(tab,SavedTab::Sql{connection_id,file:Some(file),text,..}
                    if *connection_id==id && *text!=file.base)
                })
    }

    pub(super) fn active_sql(&self, cx: &App) -> Option<Entity<SqlPanel>> {
        let id = self.center_tabs(None, cx).1?;
        self.consoles
            .iter()
            .find(|e| e.value.panel_id == id)
            .map(|e| e.value.panel.clone())
    }

    pub(super) fn file_panel(&self, path: &Path, cx: &App) -> Option<PanelId> {
        self.consoles
            .iter()
            .find(|e| {
                e.value
                    .panel
                    .read(cx)
                    .file
                    .as_ref()
                    .is_some_and(|f| f.path == path)
            })
            .map(|e| e.value.panel_id)
    }

    pub(super) fn sync_project_sidebar(&self, cx: &mut Context<Self>) {
        if !self.projects.files_visible {
            return;
        }
        let project = &self.projects.current;
        let model = SidebarModel {
            root: project.root.clone(),
            recent: self
                .projects
                .parked
                .iter()
                .filter_map(|p| p.root.clone())
                .collect(),
            connections: self
                .profiles
                .read(cx)
                .all()
                .filter(|p| is_sql_kind(p.kind))
                .map(|p| {
                    (
                        p.id,
                        p.name.clone(),
                        p.environment,
                        project.connections.contains(&p.id),
                    )
                })
                .collect(),
            selected: project.selected,
            entries: self.project_entries.clone(),
            active: self
                .active_sql(cx)
                .and_then(|panel| panel.read(cx).file.as_ref().map(|f| f.path.clone())),
            busy: self.project_scan.is_some(),
        };
        self.project_sidebar
            .update(cx, |sidebar, cx| sidebar.set(model, cx));
    }

    pub(super) fn apply_project_scope(&mut self, cx: &mut Context<Self>) {
        let current = &self.projects.current;
        let ids = current.root.as_ref().map(|_| current.connections.clone());
        self.profiles
            .update(cx, |profiles, cx| profiles.set_scope(ids, cx));
    }

    pub(super) fn scan_project(&mut self, cx: &mut Context<Self>) {
        self.project_scan = None;
        let Some(root) = self.projects.current.root.clone() else {
            self.project_entries = Rc::default();
            self.sync_project_sidebar(cx);
            return;
        };
        let query = self.project_search.clone();
        let task = cx.background_executor().spawn(async move {
            if query.is_empty() {
                project_files::scan(&root)
            } else {
                project_files::search(&root, &query)
            }
        });
        self.project_scan = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.project_scan = None;
                match result {
                    Ok(entries) => this.project_entries = entries.into(),
                    Err(err) => {
                        this.project_entries = Rc::default();
                        this.project_error(format!("{err:#}"), cx);
                    }
                }
                this.sync_project_sidebar(cx);
            });
        }));
        self.sync_project_sidebar(cx);
    }

    pub(super) fn project_error(&self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.profiles.update(cx, |model, cx| {
            model.set_status(StatusMessage::error(message), cx)
        });
    }

    fn pick_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open SQL project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(root) = paths.into_iter().next() {
                        this.project_action(ProjectAction::Switch(Some(root)), window, cx);
                    }
                }
                Ok(Err(err)) => this.project_error(err.to_string(), cx),
                _ => {}
            });
        })
        .detach();
    }

    fn switch_project(
        &mut self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.profiles.read(cx).loaded && self.session_phase != SessionPhase::Waiting,
            "Wait for the workspace to finish loading."
        );
        if let Some(path) = &root {
            ensure!(
                path.is_dir(),
                "Project folder unavailable: {}",
                path.display()
            );
        }
        if self.projects.current.root == root {
            self.show_project_files(cx);
            return Ok(());
        }
        ensure!(
            self.terminal_panels.is_empty(),
            "Close open terminals before switching projects."
        );
        ensure!(
            !self
                .consoles
                .iter()
                .any(|e| e.value.panel.read(cx).blocks_project_switch(cx)),
            "Finish running queries and resolve pending grid edits before switching projects."
        );
        ensure!(!self.mongo_panels.values().chain(self.connection_panels.values()).any(|tab|
            matches!(&tab.panel, OpenPanel::Mongo(panel) if panel.read(cx).editor_text(cx).is_some())),
            "Finish editing MongoDB documents before switching projects.");
        self.copilot.update(cx, |panel, cx| {
            panel.set_context(None, None, None, None, cx)
        });
        let mut session = self.snapshot_session(cx);
        self.projects.switch(root, &mut session);
        session.projects = Some(Box::new(self.projects.clone()));
        session.sidebar.collapsed = false;
        session.copilot.open = false;
        let was_disabled = self.session_phase == SessionPhase::Disabled;
        self.session_phase = SessionPhase::Waiting;
        for id in self.center_tabs(None, cx).0 {
            self.close_tab(id, window, cx);
        }
        self.closed_tabs.clear();
        self.last_center_panel = None;
        self.project_sidebar
            .update(cx, |sidebar, cx| sidebar.reset(window, cx));
        self.project_search.clear();
        self.project_entries = Rc::default();
        self.loaded_session = Some(LoadOutcome::Loaded(session));
        self.try_restore_session(window, cx);
        if was_disabled {
            self.session_phase = SessionPhase::Disabled;
        }
        *self
            .last_saved_session
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.mark_session_dirty(cx);
        Ok(())
    }

    // Reopening an obsolete tab must not restore an earlier file target.
    fn forget_closed_file(&mut self, path: &Path) {
        self.closed_tabs.retain(
            |tab| !matches!(tab, SavedTab::Sql { file: Some(file), .. } if file.path == path),
        );
    }

    fn open_project_file(
        &mut self,
        root: &Path,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if let Some(id) = self.file_panel(&path, cx) {
            self.select_dock_panel(id, window, cx);
            self.focus_center_tab(id, window, cx);
            return Ok(());
        }
        let project = &self.projects.current;
        let target = project.targets.get(&path);
        let connection_id = target
            .map(|(id, _)| *id)
            .or(project.selected)
            .ok_or_else(|| anyhow!("Select a project connection first."))?;
        ensure!(
            project.connections.contains(&connection_id),
            "This file's connection is no longer in the project. Restore it or use Attach to project default."
        );
        let profile = self
            .profiles
            .read(cx)
            .profile(connection_id)
            .cloned()
            .ok_or_else(|| anyhow!("The saved connection is unavailable. Choose a project connection and use Attach to project default."))?;
        ensure!(
            self.has_registered_sql_provider(connection_id, cx),
            "SQL provider unavailable."
        );
        let text = project_files::read(root, &path)?;
        let database = target.map_or_else(|| profile.database.clone(), |(_, db)| db.clone());
        self.forget_closed_file(&path);
        let tab = SavedTab::Sql {
            connection_id,
            ordinal: self.next_console_ordinal(connection_id, false, cx),
            database,
            file: Some(SqlFile {
                path,
                base: text.clone(),
            }),
            text,
            table_source: None,
        };
        let (id, view) = self.build_saved_tab(profile, tab, window, cx);
        self.add_center_panel(view, window, cx);
        self.focus_center_tab(id, window, cx);
        Ok(())
    }

    pub(super) fn project_action(
        &mut self,
        action: ProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = self.execute_project_action(action, window, cx) {
            self.project_error(format!("{err:#}"), cx);
        }
    }

    pub(super) fn prompt_save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_project_files(cx);
        if self.projects.current.root.is_none() {
            self.project_error("Open a project folder first.", cx);
        } else {
            self.project_sidebar
                .update(cx, |sidebar, cx| sidebar.prompt_save_as(window, cx));
        }
    }

    fn confirm_reload(
        &self,
        panel: Entity<SqlPanel>,
        file: SqlFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = cx.weak_entity();
        let before = panel.read(cx).file_text(cx);
        window.open_dialog(cx, move |dialog, _, _| {
            let workspace = workspace.clone();
            let before = before.clone();
            let panel = panel.clone();
            let file = file.clone();
            dialog
                .title("Discard unsaved changes?")
                .child(format!("Reload {} from disk?", file.path.display()))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("cancel-reload")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("confirm-reload")
                                .primary()
                                .label("Reload")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = workspace.update(cx, |this, cx| {
                                        if this.active_sql(cx).as_ref() == Some(&panel)
                                            && panel.read(cx).file.as_ref() == Some(&file)
                                            && panel.read(cx).file_text(cx) == before
                                            && let Err(err) =
                                                this.reload_file(&panel, &file.path, window, cx)
                                        {
                                            this.project_error(err.to_string(), cx);
                                        }
                                    });
                                }),
                        ),
                )
        });
    }

    fn reload_file(
        &mut self,
        panel: &Entity<SqlPanel>,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let root = self
            .projects
            .current
            .root
            .as_ref()
            .ok_or_else(|| anyhow!("No active project"))?;
        let text = project_files::read(root, path)?;
        panel.update(cx, |panel, cx| {
            panel.file = Some(SqlFile {
                path: path.into(),
                base: text.clone(),
            });
            panel.set_editor_text(text, window, cx);
            cx.emit(SqlPanelEvent::TitleChanged);
        });
        Ok(())
    }

    fn execute_project_action(
        &mut self,
        action: ProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        use ProjectAction::*;
        let project = &mut self.projects.current;
        match action {
            Pick => {
                self.pick_project(window, cx);
                return Ok(());
            }
            Switch(root) => return self.switch_project(root, window, cx),
            Forget(path) => {
                ensure!(
                    !self
                        .projects
                        .parked
                        .iter()
                        .any(|p| p.root.as_ref() == Some(&path) && !p.tabs.is_empty()),
                    "Close this project's saved tabs before removing it from Recents."
                );
                self.projects
                    .parked
                    .retain(|p| p.root.as_ref() != Some(&path));
            }
            Toggle(id) => {
                ensure!(project.root.is_some(), "Open a project first.");
                if project.connections.contains(&id) {
                    ensure!(
                        self.consoles.iter_connection(id).next().is_none(),
                        "Close this connection's tabs before removing it."
                    );
                    project.connections.retain(|other| *other != id);
                    if project.selected == Some(id) {
                        project.selected = project.connections.first().copied();
                    }
                } else {
                    project.connections.push(id);
                    project.selected.get_or_insert(id);
                }
                self.apply_project_scope(cx);
            }
            Select(id) => {
                ensure!(
                    project.connections.contains(&id),
                    "Add this connection to the project first."
                );
                project.selected = Some(id);
            }
            Search(query) => {
                self.project_search = query;
                self.scan_project(cx);
                return Ok(());
            }
            Refresh => {
                self.scan_project(cx);
                return Ok(());
            }
            _ => {
                let Some(root) = project.root.clone() else {
                    self.show_project_files(cx);
                    anyhow::bail!("Open a project folder first.");
                };
                match action {
                    RunScript(path) => self.review_project_script(&root, path, window, cx)?,
                    Open(path) => self.open_project_file(&root, path, window, cx)?,
                    Attach(path) => {
                        ensure!(
                            self.file_panel(&path, cx).is_none(),
                            "Close the file before changing its connection."
                        );
                        let id = self
                            .projects
                            .current
                            .selected
                            .ok_or_else(|| anyhow!("Select a project connection first."))?;
                        let profile =
                            self.profiles.read(cx).profile(id).cloned().ok_or_else(|| {
                                anyhow!("Choose an available project connection.")
                            })?;
                        project_files::read(&root, &path)?;
                        self.projects
                            .current
                            .targets
                            .insert(path.clone(), (id, profile.database.clone()));
                        self.forget_closed_file(&path);
                        self.profiles.update(cx, |m, cx| {
                            m.set_status(
                                StatusMessage::success(format!(
                                    "Attached {} to {}",
                                    path.display(),
                                    profile.name
                                )),
                                cx,
                            )
                        });
                    }
                    Transfer { from, folder, cut } => {
                        let to = project_files::transfer_destination(&root, &from, &folder, cut)?;
                        let action = if cut {
                            Rename(from.clone(), to.clone())
                        } else {
                            Duplicate(from.clone(), to.clone())
                        };
                        self.execute_project_action(action, window, cx)?;
                        self.project_sidebar.update(cx, |sidebar, cx| {
                            sidebar.transfer_completed(&from, cut, cx);
                            sidebar.reveal_path(&to, cx);
                        });
                        return Ok(());
                    }
                    NewFile(path) => {
                        project_files::save(&root, &path, "", None)?;
                        self.forget_closed_file(&path);
                        self.projects.current.targets.remove(&path);
                        self.scan_project(cx);
                        if self.projects.current.selected.is_some() {
                            self.open_project_file(&root, path, window, cx)?;
                        }
                    }
                    NewFolder(path) => {
                        project_files::create_folder(&root, &path)?;
                        self.scan_project(cx);
                    }
                    Duplicate(path, to) => {
                        ensure!(
                            self.file_panel(&to, cx).is_none(),
                            "The destination is already open."
                        );
                        project_files::duplicate(&root, &path, &to)?;
                        self.forget_closed_file(&to);
                        self.projects.current.targets.remove(&to);
                        if let Some(target) = self.projects.current.targets.get(&path).cloned() {
                            self.projects.current.targets.insert(to, target);
                        }
                        self.scan_project(cx);
                    }
                    Rename(from, to) => {
                        if from == to {
                            return Ok(());
                        }
                        ensure!(
                            !self.consoles.iter().any(|entry| entry
                                .value
                                .panel
                                .read(cx)
                                .file
                                .as_ref()
                                .is_some_and(|f| f.path.starts_with(&to))),
                            "A file at the destination is already open."
                        );
                        project_files::rename(&root, &from, &to)?;
                        self.closed_tabs.retain(|tab| !matches!(tab, SavedTab::Sql { file: Some(file), .. } if file.path.starts_with(&to)));
                        self.projects.current.relocate_targets(&from, &to);
                        for entry in self.consoles.iter() {
                            entry.value.panel.update(cx, |panel, cx| {
                                if panel.file.as_mut().is_some_and(|f| f.relocate(&from, &to)) {
                                    cx.emit(SqlPanelEvent::TitleChanged);
                                    cx.notify();
                                }
                            });
                        }
                        for tab in &mut self.closed_tabs {
                            if let SavedTab::Sql {
                                file: Some(file), ..
                            } = tab
                            {
                                file.relocate(&from, &to);
                            }
                        }
                        self.scan_project(cx);
                    }
                    Trash(path) => {
                        ensure!(
                            !self.consoles.iter().any(|e| e
                                .value
                                .panel
                                .read(cx)
                                .file
                                .as_ref()
                                .is_some_and(|f| f.path.starts_with(&path))),
                            "Close files under this path before moving it to trash."
                        );
                        project_files::trash(&root, &path)?;
                        self.projects
                            .current
                            .targets
                            .retain(|key, _| !key.starts_with(&path));
                        self.closed_tabs.retain(|t|!matches!(t,SavedTab::Sql{file:Some(f),..} if f.path.starts_with(&path)));
                        self.scan_project(cx);
                    }
                    Reload => {
                        let panel = self
                            .active_sql(cx)
                            .ok_or_else(|| anyhow!("Select an open SQL file."))?;
                        let file = panel
                            .read(cx)
                            .file
                            .clone()
                            .ok_or_else(|| anyhow!("Select a file-backed tab."))?;
                        if panel.read(cx).file_dirty(cx) {
                            self.confirm_reload(panel, file, window, cx);
                        } else {
                            self.reload_file(&panel, &file.path, window, cx)?;
                        }
                    }
                    Save | SaveAs(_) => {
                        let panel = self
                            .active_sql(cx)
                            .ok_or_else(|| anyhow!("Select a SQL console first."))?;
                        ensure!(
                            panel.read(cx).table_source().is_none(),
                            "Save queries from a SQL console, not a table preview."
                        );
                        let (path, base) = if let SaveAs(path) = action {
                            ensure!(
                                self.file_panel(&path, cx).is_none(),
                                "That file is already open."
                            );
                            (path, None)
                        } else if let Some(file) = panel.read(cx).file.clone() {
                            (file.path, Some(file.base))
                        } else {
                            self.prompt_save_as(window, cx);
                            return Ok(());
                        };
                        let text = panel.read(cx).file_text(cx);
                        project_files::save(&root, &path, &text, base.as_deref())?;
                        self.forget_closed_file(&path);
                        panel.update(cx, |panel, cx| {
                            panel.file = Some(SqlFile {
                                path: path.clone(),
                                base: text,
                            });
                            cx.emit(SqlPanelEvent::TitleChanged);
                            cx.notify();
                        });
                        self.projects.current.remember_target(panel.read(cx));
                        self.profiles.update(cx, |m, cx| {
                            m.set_status(
                                StatusMessage::success(format!("Saved {}", path.display())),
                                cx,
                            )
                        });
                        if base.is_none() {
                            self.scan_project(cx);
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        self.sync_project_sidebar(cx);
        self.mark_session_dirty(cx);
        cx.notify();
        Ok(())
    }
}
