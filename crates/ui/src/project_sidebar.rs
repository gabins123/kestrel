//! Project and SQL file controls for the workspace sidebar.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use uuid::Uuid;

use crate::project_files::Entry;
use crate::{env_style, icons::Lucide};
use kestrel_core::Environment;
use std::time::Duration;

/// Actions the workspace performs for project and SQL file controls.
#[derive(Clone, Debug)]
pub(crate) enum ProjectAction {
    Pick,
    Switch(Option<PathBuf>),
    Forget(PathBuf),
    Toggle(Uuid),
    Select(Uuid),
    Open(PathBuf),
    Search(String),
    Refresh,
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf, PathBuf),
    Trash(PathBuf),
    Save,
    SaveAs(PathBuf),
    Reload,
    Duplicate(PathBuf, PathBuf),
    Transfer {
        from: PathBuf,
        folder: PathBuf,
        cut: bool,
    },
    Attach(PathBuf),
    RunScript(PathBuf),
}

#[derive(Clone, Debug)]
struct ProjectClipboard {
    root: PathBuf,
    path: PathBuf,
    folder: bool,
    cut: bool,
}

#[derive(Clone)]
struct ProjectDrag {
    root: PathBuf,
    path: PathBuf,
    folder: bool,
}

impl Render for ProjectDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                self.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            )
    }
}

fn transfer_target(path: &Path, folder: bool) -> PathBuf {
    if folder {
        path.to_owned()
    } else {
        path.parent().unwrap_or(Path::new("")).to_owned()
    }
}

fn can_transfer_into(source: &Path, target: &Path, folder: bool, cut: bool) -> bool {
    if folder {
        source != target
            && source.parent().unwrap_or(Path::new("")) != target
            && (target.as_os_str().is_empty() || !target.starts_with(source))
    } else {
        !cut || source.parent().unwrap_or(Path::new("")) != target
    }
}

/// Snapshot rendered by the project sidebar.
#[derive(Clone, Debug, Default)]
pub(crate) struct SidebarModel {
    pub root: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub connections: Vec<(Uuid, String, Environment, bool)>,
    pub selected: Option<Uuid>,
    pub entries: Rc<[Entry]>,
    pub active: Option<PathBuf>,
    pub busy: bool,
}

#[derive(Clone, Debug)]
enum Prompt {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Move(PathBuf),
    SaveAs,
    Rename { from: PathBuf, folder: bool },
    Duplicate(PathBuf),
    ConfirmTrash(PathBuf),
}

#[derive(Default)]
struct FileTree {
    expanded: BTreeSet<PathBuf>,
    rows: Vec<usize>,
}

impl FileTree {
    fn reveal(&mut self, file: &Path) {
        self.expanded.extend(
            file.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
    }

    fn rebuild(&mut self, entries: &[Entry], searching: bool) {
        self.rows.clear();
        // The scan is depth-first. Skip each closed subtree until the next sibling.
        let mut hidden = None;
        for (index, entry) in entries.iter().enumerate() {
            if hidden.is_some_and(|parent: &Path| entry.path.starts_with(parent)) {
                continue;
            }
            self.rows.push(index);
            hidden = (!searching && entry.directory && !self.expanded.contains(&entry.path))
                .then_some(entry.path.as_path());
        }
    }
}

/// Project chooser, connection assignment, and SQL file tree.
pub(crate) struct ProjectSidebar {
    model: SidebarModel,
    search: Entity<InputState>,
    prompt_input: Option<Entity<InputState>>,
    prompt: Option<Prompt>,
    tree: FileTree,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    cursor: Option<PathBuf>,
    include_sql: bool,
    searching: bool,
    query: String,
    connections_open: bool,
    _search_events: Subscription,
    prompt_events: Option<Subscription>,
    search_task: Option<Task<()>>,
    clipboard: Option<ProjectClipboard>,
}

impl ProjectSidebar {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find files"));
        let search_events = cx.subscribe_in(
            &search,
            window,
            |this, field, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    return;
                }
                let query = field.read(cx).value().trim().to_string();
                this.search_task = None;
                if query == this.query {
                    if !query.is_empty()
                        && !this.model.busy
                        && matches!(event, InputEvent::PressEnter { .. })
                    {
                        this.select_row(0, window, cx);
                    }
                    return;
                }
                if !this.include_sql {
                    this.query = query;
                    this.refresh_rows(true);
                    cx.notify();
                    return;
                }
                if query.is_empty() || matches!(event, InputEvent::PressEnter { .. }) {
                    this.query = query.clone();
                    cx.emit(ProjectAction::Search(query));
                    return;
                }
                let timer = cx.background_executor().timer(Duration::from_millis(250));
                this.search_task = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        this.query = query.clone();
                        cx.emit(ProjectAction::Search(query));
                    });
                }));
            },
        );
        Self {
            connections_open: false,
            _search_events: search_events,
            prompt_events: None,
            search_task: None,
            clipboard: None,
            model: SidebarModel::default(),
            search,
            prompt_input: None,
            prompt: None,
            tree: FileTree::default(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            cursor: None,
            include_sql: false,
            searching: false,
            query: String::new(),
        }
    }

    pub(crate) fn set(&mut self, model: SidebarModel, cx: &mut Context<Self>) {
        if model.root != self.model.root {
            self.clipboard = None;
        }
        let changed = !Rc::ptr_eq(&model.entries, &self.model.entries);
        let switched = model.root != self.model.root || model.active != self.model.active;
        self.model = model;
        if switched {
            self.cursor = self.model.active.clone();
            if let Some(path) = &self.model.active {
                self.tree.reveal(path);
            }
        }
        if changed || switched {
            self.refresh_rows(changed);
        }
        cx.notify();
    }

    fn refresh_rows(&mut self, reset_scroll: bool) {
        self.searching = !self.query.is_empty();
        self.tree.rebuild(&self.model.entries, self.searching);
        if self.searching {
            let query = self.query.to_lowercase();
            self.tree.rows.retain(|&i| {
                let entry = &self.model.entries[i];
                !entry.directory
                    && (self.include_sql
                        || entry.path.to_string_lossy().to_lowercase().contains(&query))
            });
        }
        if self.searching && reset_scroll {
            self.cursor = None;
            if !self.tree.rows.is_empty() {
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        } else if let Some(index) = self.cursor_index() {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        } else {
            self.cursor = None;
        }
    }

    fn cursor_index(&self) -> Option<usize> {
        let path = self.cursor.as_ref().or(self.model.active.as_ref())?;
        self.tree
            .rows
            .iter()
            .position(|&i| &self.model.entries[i].path == path)
    }

    fn target_folder(&self) -> PathBuf {
        let Some(index) = self.cursor_index() else {
            return PathBuf::new();
        };
        let entry = &self.model.entries[self.tree.rows[index]];
        if entry.directory {
            entry.path.clone()
        } else {
            entry.path.parent().unwrap_or(Path::new("")).to_owned()
        }
    }

    fn set_clipboard(&mut self, path: PathBuf, folder: bool, cut: bool, cx: &mut Context<Self>) {
        if let Some(root) = &self.model.root
            && (cut || !folder)
        {
            self.clipboard = Some(ProjectClipboard {
                root: root.clone(),
                path,
                folder,
                cut,
            });
            cx.notify();
        }
    }

    fn can_paste_into(&self, folder: &Path) -> bool {
        self.clipboard.as_ref().is_some_and(|clipboard| {
            self.model.root.as_ref() == Some(&clipboard.root)
                && can_transfer_into(&clipboard.path, folder, clipboard.folder, clipboard.cut)
        })
    }

    fn paste_into(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if let Some(clipboard) = self.clipboard.clone()
            && self.can_paste_into(&folder)
        {
            cx.emit(ProjectAction::Transfer {
                from: clipboard.path,
                folder,
                cut: clipboard.cut,
            });
            cx.notify();
        }
    }

    fn drop_entry(&mut self, drag: &ProjectDrag, folder: PathBuf, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.model.root.as_ref() == Some(&drag.root)
            && can_transfer_into(&drag.path, &folder, drag.folder, true)
        {
            cx.emit(ProjectAction::Transfer {
                from: drag.path.clone(),
                folder,
                cut: true,
            });
        }
    }

    pub(crate) fn reveal_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.tree.reveal(path);
        self.cursor = Some(path.to_owned());
        cx.notify();
    }

    pub(crate) fn transfer_completed(&mut self, from: &Path, cut: bool, cx: &mut Context<Self>) {
        if cut
            && self
                .clipboard
                .as_ref()
                .is_some_and(|clipboard| clipboard.cut && clipboard.path == from)
        {
            self.clipboard = None;
            cx.notify();
        }
    }

    fn select_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&i) = self.tree.rows.get(index) {
            self.cursor = Some(self.model.entries[i].path.clone());
            self.focus.focus(window, cx);
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn activate(
        &mut self,
        path: PathBuf,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some(path.clone());
        if folder {
            self.focus.focus(window, cx);
            if !self.tree.expanded.remove(&path) {
                self.tree.expanded.insert(path);
            }
            self.refresh_rows(false);
            cx.notify();
        } else {
            cx.emit(ProjectAction::Open(path));
        }
    }

    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.prompt.is_some() {
            self.cancel_prompt(cx);
            self.focus.focus(window, cx);
            cx.stop_propagation();
            return;
        }
        if !self.focus.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if (modifiers.control || modifiers.platform) && !modifiers.alt && !modifiers.shift {
            match key {
                "c" | "x" => {
                    if let Some(index) = self.cursor_index() {
                        let entry = &self.model.entries[self.tree.rows[index]];
                        let cut = key == "x";
                        let path = entry.path.clone();
                        let folder = entry.directory;
                        if cut || !folder {
                            self.set_clipboard(path, folder, cut, cx);
                            cx.stop_propagation();
                        }
                    }
                    return;
                }
                "v" => {
                    self.paste_into(self.target_folder(), cx);
                    return;
                }
                _ => {}
            }
            return;
        }
        if modifiers != Modifiers::default() {
            return;
        }
        let current = self.cursor_index();
        let index = current.unwrap_or(0);
        let Some(&i) = self.tree.rows.get(index) else {
            return;
        };
        let entry = &self.model.entries[i];
        let path = entry.path.clone();
        let folder = entry.directory;
        let expanded = self.tree.expanded.contains(&path);
        match key {
            "down" => self.select_row(current.map_or(0, |n| n + 1), window, cx),
            "up" => self.select_row(index.saturating_sub(1), window, cx),
            "home" => self.select_row(0, window, cx),
            "end" => self.select_row(self.tree.rows.len() - 1, window, cx),
            "enter" => self.activate(path, folder, window, cx),
            "right" if folder => {
                if !expanded {
                    self.activate(path, true, window, cx);
                } else if self
                    .tree
                    .rows
                    .get(index + 1)
                    .is_some_and(|&next| self.model.entries[next].path.starts_with(&path))
                {
                    self.select_row(index + 1, window, cx);
                }
            }
            "left" if !self.searching => {
                if folder && expanded {
                    self.activate(path, true, window, cx);
                } else if let Some(parent) = path.parent()
                    && let Some(row) = self
                        .tree
                        .rows
                        .iter()
                        .position(|&i| self.model.entries[i].path == parent)
                {
                    self.select_row(row, window, cx);
                }
            }
            "f2" if current.is_some() => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.begin_prompt(
                    Prompt::Rename { from: path, folder },
                    "Name",
                    name,
                    window,
                    cx,
                );
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.prompt_input = None;
        self.connections_open = false;
        self.search_task = None;
        self.prompt_events = None;
        self.query.clear();
        self.include_sql = false;
        self.clipboard = None;
        self.cursor = None;
        self.model = SidebarModel::default();
        self.tree = FileTree::default();
        self.scroll = UniformListScrollHandle::new();
        self.searching = false;
        self.search
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        cx.notify();
    }

    fn begin_prompt(
        &mut self,
        prompt: Prompt,
        placeholder: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        });
        self.prompt_events =
            Some(
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    ) {
                        this.submit_prompt(cx);
                    }
                }),
            );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            if matches!(prompt, Prompt::Rename { .. }) {
                input.select_all(window, cx);
            }
        });
        self.prompt_input = Some(input);
        self.prompt = Some(prompt);
        cx.notify();
    }

    fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        self.prompt_events = None;
        let value = self
            .prompt_input
            .take()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let path = PathBuf::from(value.trim());
        let action = match prompt {
            Prompt::NewFile(parent) if !path.as_os_str().is_empty() => {
                let mut to = parent.join(path);
                if to.extension().is_none() {
                    to.set_extension("sql");
                }
                Some(ProjectAction::NewFile(to))
            }
            Prompt::NewFolder(parent) if !path.as_os_str().is_empty() => {
                Some(ProjectAction::NewFolder(parent.join(path)))
            }
            Prompt::SaveAs if !path.as_os_str().is_empty() => Some(ProjectAction::SaveAs(path)),
            Prompt::Rename { from, folder } if !path.as_os_str().is_empty() => {
                let mut to = from.with_file_name(path);
                if !folder && to.extension().is_none() {
                    to.set_extension("sql");
                }
                Some(ProjectAction::Rename(from, to))
            }
            Prompt::Move(from) if !path.as_os_str().is_empty() => {
                Some(ProjectAction::Rename(from, path))
            }
            Prompt::Duplicate(from) if !path.as_os_str().is_empty() => {
                Some(ProjectAction::Duplicate(from, path))
            }
            Prompt::ConfirmTrash(path) => Some(ProjectAction::Trash(path)),
            _ => None,
        };
        if let Some(action) = action {
            match &action {
                ProjectAction::NewFile(path)
                | ProjectAction::NewFolder(path)
                | ProjectAction::Duplicate(_, path)
                | ProjectAction::Rename(_, path) => {
                    self.tree.reveal(path);
                    self.cursor = Some(path.clone());
                }
                _ => {}
            }
            cx.emit(action);
        }
        cx.notify();
    }

    fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        self.prompt_input = None;
        self.prompt_events = None;
        cx.notify();
    }

    pub(crate) fn prompt_save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_prompt(
            Prompt::SaveAs,
            "queries/query.sql",
            String::new(),
            window,
            cx,
        );
    }

    fn render_project_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let current_root = self.model.root.clone().unwrap_or_default();
        let clipboard = self.clipboard.clone();
        let recent = self.model.recent.clone();
        let root_label = self.model.root.as_ref().map_or_else(
            || "Open Project…".to_string(),
            |root| {
                root.file_name().map_or_else(
                    || root.display().to_string(),
                    |name| name.to_string_lossy().to_string(),
                )
            },
        );
        let button = Button::new("project-picker")
            .small()
            .ghost()
            .flex_1()
            .min_w_0()
            .truncate()
            .icon(Lucide::FolderOpen)
            .tooltip(
                self.model
                    .root
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            )
            .label(root_label)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                menu = Self::entry_menu(
                    menu.min_w(px(230.)).label("Project root"),
                    &weak,
                    Path::new(""),
                    true,
                    current_root.clone(),
                    clipboard.clone(),
                )
                .separator()
                .item(PopupMenuItem::new("Open project folder…").on_click({
                    let weak = weak.clone();
                    move |_, _, cx| {
                        let _ = weak.update(cx, |_, cx| cx.emit(ProjectAction::Pick));
                    }
                }))
                .item(PopupMenuItem::new("Close project").on_click({
                    let weak = weak.clone();
                    move |_, _, cx| {
                        let _ = weak.update(cx, |_, cx| cx.emit(ProjectAction::Switch(None)));
                    }
                }));
                if !recent.is_empty() {
                    menu = menu.separator().label("Recent projects");
                    for path in &recent {
                        let path = path.clone();
                        let label = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |name| name.to_string_lossy().to_string(),
                        );
                        let display = path.display().to_string();
                        let switch_weak = weak.clone();
                        let forget_weak = weak.clone();
                        let switch_path = path.clone();
                        let forget_path = path.clone();
                        menu = menu
                            .item(
                                PopupMenuItem::new(format!("Open {label} ({display})")).on_click(
                                    move |_, _, cx| {
                                        let _ = switch_weak.update(cx, |_, cx| {
                                            cx.emit(ProjectAction::Switch(Some(
                                                switch_path.clone(),
                                            )));
                                        });
                                    },
                                ),
                            )
                            .item(PopupMenuItem::new(format!("Forget {label}")).on_click(
                                move |_, _, cx| {
                                    let _ = forget_weak.update(cx, |_, cx| {
                                        cx.emit(ProjectAction::Forget(forget_path.clone()));
                                    });
                                },
                            ));
                    }
                }
                menu
            });
        button.into_any_element()
    }

    fn render_connections(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let target = self
            .model
            .connections
            .iter()
            .find(|(id, _, _, _)| Some(*id) == self.model.selected);
        let label = target
            .map(|(_, name, _, _)| name.clone())
            .unwrap_or_else(|| "Choose a connection".into());
        let mut view = v_flex().w_full().gap_1().px_2().pb_2().child(
            h_flex()
                .id("project-target")
                .w_full()
                .gap_2()
                .px_2()
                .h(px(30.))
                .rounded(theme.radius)
                .bg(theme.secondary)
                .hover(|r| r.bg(theme.list_hover))
                .cursor_pointer()
                .child(
                    Icon::from(Lucide::Database)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
                .child(div().min_w_0().flex_1().truncate().text_sm().child(label))
                .when_some(target, |row, (_, _, env, _)| {
                    row.child(env_style::tag(*env))
                })
                .child(
                    Icon::from(if self.connections_open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .xsmall(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connections_open = !this.connections_open;
                    cx.notify();
                })),
        );
        if !self.connections_open {
            return view.into_any_element();
        }
        let mut list = v_flex()
            .id("project-connections")
            .w_full()
            .max_h(px(154.))
            .overflow_y_scroll();
        if self.model.connections.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_xs()
                    .child("Create a SQL connection in Database first."),
            );
        }
        for (id, name, env, included) in &self.model.connections {
            let (id, included) = (*id, *included);
            let selected = Some(id) == self.model.selected;
            list = list.child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .rounded(theme.radius)
                    .when(selected, |row| row.bg(theme.list_active))
                    .child(
                        h_flex()
                            .id(format!("target-{id}"))
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .px_1()
                            .gap_1()
                            .cursor_pointer()
                            .hover(|row| row.bg(theme.list_hover))
                            .child(
                                div()
                                    .text_sm()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(env_style::tag(*env))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !included {
                                    cx.emit(ProjectAction::Toggle(id));
                                }
                                cx.emit(ProjectAction::Select(id));
                                this.connections_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("membership-{id}"))
                            .ghost()
                            .xsmall()
                            .icon(if included {
                                Lucide::Check
                            } else {
                                Lucide::Plus
                            })
                            .tooltip(format!(
                                "{} {name}",
                                if included { "Unlink" } else { "Add" }
                            ))
                            .on_click(
                                cx.listener(move |_, _, _, cx| cx.emit(ProjectAction::Toggle(id))),
                            ),
                    ),
            );
        }
        view = view
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Default for new tabs"),
            )
            .child(list);
        view.into_any_element()
    }

    fn render_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        let theme = cx.theme().clone();
        let verb = match prompt {
            Prompt::NewFile(_) | Prompt::NewFolder(_) => "Create",
            Prompt::Rename { .. } | Prompt::Move(_) => "Apply",
            Prompt::Duplicate(_) => "Duplicate",
            Prompt::SaveAs => "Save",
            Prompt::ConfirmTrash(_) => "Move to trash",
        };
        let title = match prompt {
            Prompt::NewFile(_) => "New SQL file",
            Prompt::NewFolder(_) => "New folder",
            Prompt::SaveAs => "Save console as",
            Prompt::Rename { .. } => "Rename",
            Prompt::Move(_) => "Move to project path",
            Prompt::Duplicate(_) => "Duplicate SQL file",
            Prompt::ConfirmTrash(_) => "Move this item to project trash?",
        };
        let mut content = v_flex()
            .w_full()
            .gap_2()
            .p_2()
            .rounded(theme.radius)
            .bg(theme.secondary)
            .child(div().text_xs().font_medium().child(title));
        if let Prompt::NewFile(parent) | Prompt::NewFolder(parent) = prompt
            && !parent.as_os_str().is_empty()
        {
            content = content.child(
                div()
                    .text_xs()
                    .truncate()
                    .child(parent.display().to_string()),
            );
        }
        if let Prompt::ConfirmTrash(path) = prompt {
            content = content.child(div().text_sm().child(path.display().to_string()));
        }
        if let Some(input) = &self.prompt_input {
            content = content.child(Input::new(input).small().w_full());
        }
        content = content.child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("project-prompt-cancel")
                        .xsmall()
                        .compact()
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_prompt(cx))),
                )
                .child(
                    Button::new("project-prompt-submit")
                        .xsmall()
                        .compact()
                        .primary()
                        .label(verb)
                        .on_click(cx.listener(|this, _, _, cx| this.submit_prompt(cx))),
                ),
        );
        Some(content.into_any_element())
    }

    fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.tree.rows.is_empty() {
            return v_flex()
                .flex_1()
                .child(
                    div()
                        .py_5()
                        .px_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(if self.model.busy {
                            "Searching…"
                        } else if self.query.is_empty() {
                            "No SQL files yet. Create a file to get started."
                        } else {
                            "No matches. Try another name or SQL fragment."
                        }),
                )
                .into_any_element();
        }
        let entity = cx.entity();
        uniform_list(
            "project-file-tree",
            self.tree.rows.len(),
            move |range, _, cx| {
                entity.update(cx, |this, cx| {
                    range
                        .filter_map(|index| {
                            let entry = this.model.entries.get(*this.tree.rows.get(index)?)?;
                            Some(this.render_row(index, entry, cx))
                        })
                        .collect::<Vec<_>>()
                })
            },
        )
        .track_scroll(&self.scroll)
        .w_full()
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    fn render_row(&self, index: usize, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let path = entry.path.clone();
        let folder = entry.directory;
        let searching = self.searching;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let parent = path
            .parent()
            .filter(|p| searching && !p.as_os_str().is_empty());
        let depth = if searching {
            0
        } else {
            path.components().count().saturating_sub(1).min(7)
        };
        let selected = self.cursor.as_ref().or(self.model.active.as_ref()) == Some(&path);
        let closed = !self.tree.expanded.contains(&path);
        let icon = if !folder {
            Lucide::FileCode
        } else if searching || closed {
            Lucide::Folder
        } else {
            Lucide::FolderOpen
        };
        let click_path = path.clone();
        let weak = cx.weak_entity();
        let context_path = path.clone();
        let context_entity = weak.clone();
        let menu_root = self.model.root.clone().unwrap_or_default();
        let menu_clipboard = self.clipboard.clone();
        let menu_clipboard_for_dropdown = menu_clipboard.clone();
        let menu_clipboard_for_context = menu_clipboard;
        let drag = self.model.root.as_ref().map(|root| ProjectDrag {
            root: root.clone(),
            path: path.clone(),
            folder,
        });
        let drop_folder = transfer_target(&path, folder);
        let drop_folder_for_style = drop_folder.clone();
        let drop_root = self.model.root.clone();
        let drop_root_for_style = drop_root.clone();
        let group: SharedString = format!("project-row-{index}").into();
        let row = h_flex()
            .id(("project-row", index))
            .group(group.clone())
            .h(px(if searching { 42. } else { 26. }))
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .pl(px(4. + depth as f32 * 12.))
            .pr_1()
            .rounded(theme.radius)
            .when(selected, |row| row.bg(theme.list_active))
            .hover(|row| row.bg(theme.list_hover))
            .child(
                h_flex()
                    .id(("project-entry", index))
                    .flex_1()
                    .min_w_0()
                    .py_1()
                    .gap_2()
                    .when(folder && !searching, |row| {
                        row.child(
                            Icon::from(if closed {
                                Lucide::ChevronRight
                            } else {
                                Lucide::ChevronDown
                            })
                            .xsmall()
                            .text_color(theme.muted_foreground),
                        )
                    })
                    .when(!folder && !searching, |row| row.pl(px(20.)))
                    .child(Icon::from(icon).small().text_color(if folder {
                        theme.muted_foreground
                    } else {
                        theme.link
                    }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .when(folder || selected, |label| label.font_semibold())
                                    .child(name),
                            )
                            .when_some(parent, |col, parent| {
                                col.child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(parent.display().to_string()),
                                )
                            }),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if folder {
                            this.activate(click_path.clone(), true, window, cx);
                        } else {
                            this.select_row(index, window, cx);
                            if event.click_count() > 1 {
                                cx.emit(ProjectAction::Open(click_path.clone()));
                            }
                        }
                    })),
            )
            .child(
                div().invisible().group_hover(group, |s| s.visible()).child(
                    Button::new(("project-actions", index))
                        .xsmall()
                        .compact()
                        .ghost()
                        .icon(Lucide::Ellipsis)
                        .accessibility_label("File actions")
                        .tooltip(path.display().to_string())
                        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                            Self::entry_menu(
                                menu,
                                &weak,
                                &path,
                                folder,
                                menu_root.clone(),
                                menu_clipboard_for_dropdown.clone(),
                            )
                        }),
                ),
            );
        row.when_some(drag, |row, drag| {
            row.cursor_grab()
                .on_drag(drag.clone(), |drag: &ProjectDrag, _, _, cx| {
                    cx.new(|_| drag.clone())
                })
                .drag_over::<ProjectDrag>(move |style, drag, _, cx| {
                    if drop_root_for_style.as_ref() == Some(&drag.root)
                        && can_transfer_into(&drag.path, &drop_folder_for_style, drag.folder, true)
                    {
                        style.border_1().border_color(cx.theme().drag_border)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, drag: &ProjectDrag, _, cx| {
                    this.drop_entry(drag, drop_folder.clone(), cx);
                }))
        })
        .context_menu(move |menu, _, _| {
            Self::entry_menu(
                menu,
                &context_entity,
                &context_path,
                folder,
                drop_root.clone().unwrap_or_default(),
                menu_clipboard_for_context.clone(),
            )
        })
        .into_any_element()
    }

    fn entry_menu(
        mut menu: PopupMenu,
        weak: &WeakEntity<Self>,
        path: &Path,
        folder: bool,
        root: PathBuf,
        clipboard: Option<ProjectClipboard>,
    ) -> PopupMenu {
        let action = |title: &'static str, prompt: Prompt, value: String| {
            let weak = weak.clone();
            PopupMenuItem::new(title).on_click(move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if matches!(prompt, Prompt::ConfirmTrash(_)) {
                        this.prompt_input = None;
                        this.prompt_events = None;
                        this.prompt = Some(prompt.clone());
                        cx.notify();
                    } else {
                        this.begin_prompt(
                            prompt.clone(),
                            "Relative path",
                            value.clone(),
                            window,
                            cx,
                        );
                    }
                });
            })
        };
        if folder {
            menu = menu
                .item(action(
                    "New SQL file…",
                    Prompt::NewFile(path.to_owned()),
                    String::new(),
                ))
                .item(action(
                    "New folder…",
                    Prompt::NewFolder(path.to_owned()),
                    String::new(),
                ));
        } else {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let copy = path.with_file_name(format!("{stem} copy.sql"));
            menu = menu.item(action(
                "Duplicate…",
                Prompt::Duplicate(path.to_owned()),
                copy.display().to_string(),
            ));
        }
        if !path.as_os_str().is_empty() {
            let cut_weak = weak.clone();
            let cut_path = path.to_owned();
            menu = menu.item(PopupMenuItem::new("Cut").on_click(move |_, _, cx| {
                let _ = cut_weak.update(cx, |this, cx| {
                    this.set_clipboard(cut_path.clone(), folder, true, cx);
                });
            }));
            if !folder {
                let copy_weak = weak.clone();
                let copy_path = path.to_owned();
                menu = menu.item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
                    let _ = copy_weak.update(cx, |this, cx| {
                        this.set_clipboard(copy_path.clone(), false, false, cx);
                    });
                }));
                let script_entity = weak.clone();
                let script_path = path.to_owned();
                menu = menu.item(
                    PopupMenuItem::new("Run SQL Script…")
                        .icon(Lucide::Play)
                        .on_click(move |_, _, cx| {
                            let _ = script_entity.update(cx, |_, cx| {
                                cx.emit(ProjectAction::RunScript(script_path.clone()))
                            });
                        }),
                );
                let attach_weak = weak.clone();
                let attach_path = path.to_owned();
                menu = menu.item(PopupMenuItem::new("Attach to project default").on_click(
                    move |_, _, cx| {
                        let _ = attach_weak.update(cx, |_, cx| {
                            cx.emit(ProjectAction::Attach(attach_path.clone()));
                        });
                    },
                ));
            }
        }
        let target_folder = transfer_target(path, folder);
        let can_paste = clipboard.as_ref().is_some_and(|clipboard| {
            clipboard.root == root
                && can_transfer_into(
                    &clipboard.path,
                    &target_folder,
                    clipboard.folder,
                    clipboard.cut,
                )
        });
        let paste_weak = weak.clone();
        menu = menu.item(
            PopupMenuItem::new("Paste into this folder")
                .disabled(!can_paste)
                .on_click(move |_, _, cx| {
                    let _ = paste_weak.update(cx, |this, cx| {
                        this.paste_into(target_folder.clone(), cx);
                    });
                }),
        );
        if path.as_os_str().is_empty() {
            return menu;
        }
        menu.item(action(
            "Rename…",
            Prompt::Rename {
                from: path.to_owned(),
                folder,
            },
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ))
        .item(action(
            "Move…",
            Prompt::Move(path.to_owned()),
            path.display().to_string(),
        ))
        .item(action(
            "Move to trash…",
            Prompt::ConfirmTrash(path.to_owned()),
            String::new(),
        ))
    }
}

impl EventEmitter<ProjectAction> for ProjectSidebar {}

impl Render for ProjectSidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let view = v_flex()
            .id("project-sidebar")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::tree_key))
            .size_full()
            .min_h_0()
            .overflow_hidden();
        if self.model.root.is_none() {
            let mut empty =
                view.p_3()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(div().text_sm().font_semibold().child("SQL projects"))
                    .child(
                        div().text_sm().text_color(theme.muted_foreground).child(
                            "Open a folder to browse scripts and choose database connections.",
                        ),
                    )
                    .child(
                        Button::new("open-project")
                            .primary()
                            .small()
                            .icon(Lucide::FolderOpen)
                            .label("Open folder…")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Pick))),
                    );
            if !self.model.recent.is_empty() {
                empty = empty.child(
                    div()
                        .pt_3()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child("Recent projects"),
                );
                for (i, path) in self.model.recent.iter().enumerate() {
                    let path = path.clone();
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    empty = empty.child(
                        h_flex()
                            .id(("recent-project", i))
                            .w_full()
                            .gap_2()
                            .p_1()
                            .cursor_pointer()
                            .hover(|r| r.bg(theme.list_hover))
                            .child(
                                Icon::from(Lucide::Folder)
                                    .small()
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().text_sm().child(name))
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(theme.muted_foreground)
                                            .child(path.display().to_string()),
                                    ),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ProjectAction::Switch(Some(path.clone())))
                            })),
                    );
                }
            }
            return empty.into_any_element();
        }
        let count = if self.searching {
            self.tree.rows.len()
        } else {
            self.model.entries.iter().filter(|e| !e.directory).count()
        };
        let project_root_for_drop = self.model.root.clone();
        let mut view = view
            .child(
                h_flex()
                    .drag_over::<ProjectDrag>(move |style, drag, _, cx| {
                        if project_root_for_drop.as_ref() == Some(&drag.root) {
                            style.border_1().border_color(cx.theme().drag_border)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(|this, drag: &ProjectDrag, _, cx| {
                        this.drop_entry(drag, PathBuf::new(), cx);
                    }))
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(self.render_project_picker(cx))
                    .child(
                        Button::new("project-collapse")
                            .small()
                            .ghost()
                            .icon(Lucide::Minimize2)
                            .tooltip("Collapse all folders")
                            .disabled(self.searching || self.tree.expanded.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cursor = None;
                                this.tree.expanded.clear();
                                this.tree.rebuild(&this.model.entries, false);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_connections(cx))
            .child(
                h_flex()
                    .border_t_1()
                    .border_color(theme.border)
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(div().text_sm().font_semibold().child("Files"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        if self.model.busy {
                            "…".to_string()
                        } else {
                            count.to_string()
                        },
                    ))
                    .child(div().flex_1())
                    .child(
                        Button::new("project-new-file")
                            .small()
                            .ghost()
                            .icon(Lucide::FilePlus)
                            .tooltip("New SQL file")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_prompt(
                                    Prompt::NewFile(this.target_folder()),
                                    "query.sql",
                                    String::new(),
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("project-new-folder")
                            .small()
                            .ghost()
                            .icon(Lucide::FolderPlus)
                            .tooltip("New folder")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_prompt(
                                    Prompt::NewFolder(this.target_folder()),
                                    "Folder name",
                                    String::new(),
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("project-refresh")
                            .small()
                            .ghost()
                            .icon(Lucide::RefreshCw)
                            .tooltip("Refresh files")
                            .disabled(self.model.busy)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Refresh))),
                    ),
            )
            .child(
                h_flex()
                    .px_2()
                    .pb_1()
                    .gap_1()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search)
                                .small()
                                .w_full()
                                .cleanable(true)
                                .prefix(
                                    Icon::from(Lucide::Search)
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                ),
                        ),
                    )
                    .child(
                        Button::new("search-sql")
                            .small()
                            .ghost()
                            .label("SQL")
                            .selected(self.include_sql)
                            .tooltip("Include SQL contents on disk")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_task = None;
                                this.include_sql = !this.include_sql;
                                this.query = this.search.read(cx).value().trim().to_string();
                                let query = if this.include_sql {
                                    this.query.clone()
                                } else {
                                    String::new()
                                };
                                cx.emit(ProjectAction::Search(query));
                            })),
                    ),
            );
        if let Some(prompt) = self.render_prompt(cx) {
            view = view.child(div().px_2().child(prompt));
        }
        view.child(self.render_file_tree(cx))
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("project-save")
                            .small()
                            .ghost()
                            .icon(Lucide::Save)
                            .label("Save")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Save))),
                    )
                    .child(
                        Button::new("project-save-as")
                            .small()
                            .ghost()
                            .label("Save as…")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.prompt_save_as(window, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("project-reload")
                            .small()
                            .ghost()
                            .icon(Lucide::Undo2)
                            .tooltip("Reload from disk")
                            .disabled(self.model.active.is_none())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Reload))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, FileTree, Path};

    fn sample() -> Vec<Entry> {
        [
            "sales/",
            "sales/us/",
            "sales/us/week.sql",
            "sales/month.sql",
            "sales_archive/",
            "sales_archive/year.sql",
            "root.sql",
        ]
        .into_iter()
        .map(|name| Entry {
            directory: name.ends_with('/'),
            path: name.trim_end_matches('/').into(),
        })
        .collect()
    }

    #[test]
    fn reveal_expands_only_ancestors_and_handles_similar_names() {
        let entries = sample();
        let mut tree = FileTree::default();
        tree.rebuild(&entries, false);
        assert_eq!(tree.rows, [0, 4, 6]);
        tree.reveal(Path::new("sales/us/week.sql"));
        tree.rebuild(&entries, false);
        assert_eq!(tree.rows, [0, 1, 2, 3, 4, 6]);
        tree.expanded.clear();
        tree.rebuild(&entries, false);
        assert_eq!(tree.rows, [0, 4, 6]);
    }

    #[test]
    fn search_exposes_matches_and_preserves_expansion() {
        let entries = sample();
        let mut tree = FileTree::default();
        tree.expanded.insert("sales".into());
        tree.rebuild(&entries, true);
        assert_eq!(tree.rows, [0, 1, 2, 3, 4, 5, 6]);
        tree.rebuild(&entries, false);
        assert_eq!(tree.rows, [0, 1, 3, 4, 6]);
    }

    #[test]
    fn file_transfer_checks_preserve_project_tree_boundaries() {
        assert!(!super::can_transfer_into(
            Path::new("reports/month.sql"),
            Path::new("reports"),
            false,
            true,
        ));
        assert!(super::can_transfer_into(
            Path::new("reports/month.sql"),
            Path::new("reports"),
            false,
            false,
        ));
        assert!(!super::can_transfer_into(
            Path::new("reports"),
            Path::new("reports/archive"),
            true,
            true,
        ));
        assert!(!super::can_transfer_into(
            Path::new("reports"),
            Path::new(""),
            true,
            true,
        ));
    }

    #[gpui_kit::test]
    fn projects_reveal_shared_paths_and_support_keyboard_navigation(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::{ProjectSidebar, Prompt, SidebarModel};
        use gpui_kit::{AppContext as _, component::Root};
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::init);
        let captured = Rc::new(RefCell::new(None));
        let capture = captured.clone();
        let (_, vcx) = cx.add_window_view(move |window, cx| {
            let sidebar = cx.new(|cx| ProjectSidebar::new(window, cx));
            *capture.borrow_mut() = Some(sidebar.clone());
            Root::new(sidebar, window, cx)
        });
        let sidebar = captured.borrow_mut().take().unwrap();
        for root in ["one", "two"] {
            vcx.update(|window, cx| {
                sidebar.update(cx, |this, cx| {
                    this.reset(window, cx);
                    this.set(
                        SidebarModel {
                            root: Some(root.into()),
                            entries: sample().into(),
                            active: Some("sales/us/week.sql".into()),
                            ..Default::default()
                        },
                        cx,
                    );
                    assert_eq!(this.cursor_index(), Some(2));
                    this.focus.focus(window, cx);
                });
                let _ = window.draw(cx);
            });
            vcx.simulate_keystrokes("left");
            sidebar.read_with(vcx, |this, _| assert_eq!(this.cursor_index(), Some(1)));
            vcx.simulate_keystrokes("right f2");
            sidebar.read_with(vcx, |this, cx| {
                assert!(matches!(this.prompt, Some(Prompt::Rename { .. })));
                assert_eq!(
                    this.prompt_input
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .value()
                        .as_ref(),
                    "week.sql"
                );
                assert_eq!(this.target_folder(), Path::new("sales/us"));
            });
        }
    }

    #[gpui_kit::test]
    fn keyboard_copy_and_paste_emit_project_scoped_transfer(cx: &mut gpui_kit::TestAppContext) {
        use super::{ProjectAction, ProjectSidebar, SidebarModel};
        use gpui_kit::{AppContext as _, component::Root};
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::init);
        let captured = Rc::new(RefCell::new(None));
        let capture = captured.clone();
        let (_, vcx) = cx.add_window_view(move |window, cx| {
            let sidebar = cx.new(|cx| ProjectSidebar::new(window, cx));
            *capture.borrow_mut() = Some(sidebar.clone());
            Root::new(sidebar, window, cx)
        });
        let sidebar = captured.borrow_mut().take().unwrap();
        let actions = Rc::new(RefCell::new(Vec::new()));
        let captured_actions = actions.clone();
        let _subscription = vcx.update(|_, cx| {
            cx.subscribe(&sidebar, move |_, action: &ProjectAction, _| {
                captured_actions.borrow_mut().push(action.clone());
            })
        });
        vcx.update(|window, cx| {
            sidebar.update(cx, |this, cx| {
                this.set(
                    SidebarModel {
                        root: Some("project".into()),
                        entries: sample().into(),
                        ..Default::default()
                    },
                    cx,
                );
                this.tree.reveal(Path::new("sales/us/week.sql"));
                this.tree.rebuild(&this.model.entries, false);
                this.cursor = Some("root.sql".into());
                this.focus.focus(window, cx);
            });
            let _ = window.draw(cx);
        });
        vcx.simulate_keystrokes("ctrl-c");
        vcx.update(|window, cx| {
            sidebar.update(cx, |this, cx| {
                this.cursor = Some("sales/us".into());
                this.focus.focus(window, cx);
            });
        });
        vcx.simulate_keystrokes("ctrl-v");
        let actions = actions.borrow();
        assert!(matches!(
            actions.last(),
            Some(ProjectAction::Transfer { from, folder, cut: false })
                if from == Path::new("root.sql") && folder == Path::new("sales/us")
        ));
        sidebar.read_with(vcx, |this, _| {
            let clipboard = this.clipboard.as_ref().unwrap();
            assert_eq!(clipboard.root, Path::new("project"));
            assert_eq!(clipboard.path, Path::new("root.sql"));
            assert!(!clipboard.cut);
        });
    }
}
