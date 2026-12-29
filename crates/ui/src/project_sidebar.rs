//! Project and SQL file controls for the workspace sidebar.

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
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
}

/// Snapshot rendered by the project sidebar.
#[derive(Clone, Debug, Default)]
pub(crate) struct SidebarModel {
    pub root: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub connections: Vec<(Uuid, String, Environment, bool)>,
    pub selected: Option<Uuid>,
    pub entries: Vec<Entry>,
    pub active: Option<PathBuf>,
    pub busy: bool,
}

#[derive(Clone, Debug)]
enum Prompt {
    NewFile,
    NewFolder,
    SaveAs,
    Rename(PathBuf),
    Duplicate(PathBuf),
    ConfirmTrash(PathBuf),
}

/// Project chooser, connection assignment, and SQL file tree.
pub(crate) struct ProjectSidebar {
    model: SidebarModel,
    search: Entity<InputState>,
    prompt_input: Option<Entity<InputState>>,
    prompt: Option<Prompt>,
    collapsed: BTreeSet<PathBuf>,
    query: String,
    connections_open: bool,
    _search_events: Subscription,
    prompt_events: Option<Subscription>,
    search_task: Option<Task<()>>,
}

impl ProjectSidebar {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search files and SQL"));
        let search_events =
            cx.subscribe_in(&search, window, |this, field, event: &InputEvent, _, cx| {
                if !matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    return;
                }
                let query = field.read(cx).value().trim().to_string();
                this.search_task = None;
                if query == this.query {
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
            });
        Self {
            connections_open: false,
            _search_events: search_events,
            prompt_events: None,
            search_task: None,
            model: SidebarModel::default(),
            search,
            prompt_input: None,
            prompt: None,
            collapsed: BTreeSet::new(),
            query: String::new(),
        }
    }

    pub(crate) fn set(&mut self, model: SidebarModel, cx: &mut Context<Self>) {
        self.model = model;
        cx.notify();
    }

    pub(crate) fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.prompt_input = None;
        self.connections_open = false;
        self.search_task = None;
        self.prompt_events = None;
        self.query.clear();
        self.collapsed.clear();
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
        input.update(cx, |input, cx| input.focus(window, cx));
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
            Prompt::NewFile if !path.as_os_str().is_empty() => Some(ProjectAction::NewFile(path)),
            Prompt::NewFolder if !path.as_os_str().is_empty() => {
                Some(ProjectAction::NewFolder(path))
            }
            Prompt::SaveAs if !path.as_os_str().is_empty() => Some(ProjectAction::SaveAs(path)),
            Prompt::Rename(from) if !path.as_os_str().is_empty() => {
                Some(ProjectAction::Rename(from, path))
            }
            Prompt::Duplicate(from) if !path.as_os_str().is_empty() => {
                Some(ProjectAction::Duplicate(from, path))
            }
            Prompt::ConfirmTrash(path) => Some(ProjectAction::Trash(path)),
            _ => None,
        };
        if let Some(action) = action {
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
                menu = menu
                    .min_w(px(230.))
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
            Prompt::NewFile | Prompt::NewFolder => "Create",
            Prompt::Rename(_) => "Apply",
            Prompt::Duplicate(_) => "Duplicate",
            Prompt::SaveAs => "Save",
            Prompt::ConfirmTrash(_) => "Move to trash",
        };
        let title = match prompt {
            Prompt::NewFile => "New SQL file",
            Prompt::NewFolder => "New folder",
            Prompt::SaveAs => "Save console as",
            Prompt::Rename(_) => "Rename or move",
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
        let mut tree = v_flex()
            .id("project-file-tree")
            .w_full()
            .flex_1()
            .min_h_0()
            .gap_0p5()
            .overflow_y_scroll();
        let visible: Vec<_> = self
            .model
            .entries
            .iter()
            .filter(|entry| {
                !self.query.is_empty()
                    || !entry
                        .path
                        .ancestors()
                        .skip(1)
                        .any(|path| self.collapsed.contains(path))
            })
            .cloned()
            .collect();
        if visible.is_empty() {
            tree = tree.child(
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
            );
        }
        for (index, entry) in visible.into_iter().enumerate() {
            let path = entry.path;
            let folder = entry.directory;
            let searching = !self.query.is_empty();
            let name = if searching {
                path.display().to_string()
            } else {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            let depth = if searching {
                0
            } else {
                path.components().count().saturating_sub(1).min(7)
            };
            let selected = self.model.active.as_ref() == Some(&path);
            let closed = self.collapsed.contains(&path);
            let icon = if !folder {
                Lucide::FileCode
            } else if searching || closed {
                Lucide::Folder
            } else {
                Lucide::FolderOpen
            };
            let click_path = path.clone();
            let weak = cx.weak_entity();
            tree = tree.child(
                h_flex()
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
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .when(folder || selected, |label| label.font_semibold())
                                    .child(name),
                            )
                            .when(!folder || !searching, |row| {
                                row.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if folder {
                                            if !this.collapsed.remove(&click_path) {
                                                this.collapsed.insert(click_path.clone());
                                            }
                                            cx.notify();
                                        } else {
                                            cx.emit(ProjectAction::Open(click_path.clone()));
                                        }
                                    }))
                            }),
                    )
                    .child(
                        Button::new(("project-actions", index))
                            .xsmall()
                            .compact()
                            .ghost()
                            .icon(Lucide::Ellipsis)
                            .accessibility_label("File actions")
                            .tooltip(path.display().to_string())
                            .dropdown_menu_with_anchor(
                                Anchor::BottomRight,
                                move |mut menu, _, _| {
                                    let action =
                                        |title: &'static str, prompt: Prompt, value: String| {
                                            let weak = weak.clone();
                                            PopupMenuItem::new(title).on_click(
                                                move |_, window, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        if matches!(prompt, Prompt::ConfirmTrash(_))
                                                        {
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
                                                },
                                            )
                                        };
                                    if folder {
                                        let prefix = format!("{}/", path.display());
                                        menu = menu
                                            .item(action(
                                                "New SQL file…",
                                                Prompt::NewFile,
                                                prefix.clone(),
                                            ))
                                            .item(action("New folder…", Prompt::NewFolder, prefix));
                                    } else {
                                        let stem =
                                            path.file_stem().unwrap_or_default().to_string_lossy();
                                        let copy = path.with_file_name(format!("{stem} copy.sql"));
                                        menu = menu.item(action(
                                            "Duplicate…",
                                            Prompt::Duplicate(path.clone()),
                                            copy.display().to_string(),
                                        ));
                                    }
                                    menu.item(action(
                                        "Rename or move…",
                                        Prompt::Rename(path.clone()),
                                        path.display().to_string(),
                                    ))
                                    .item(action(
                                        "Move to trash…",
                                        Prompt::ConfirmTrash(path.clone()),
                                        String::new(),
                                    ))
                                },
                            ),
                    ),
            );
        }
        tree.into_any_element()
    }
}

impl EventEmitter<ProjectAction> for ProjectSidebar {}

impl Render for ProjectSidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let view = v_flex()
            .id("project-sidebar")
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
        let count = self.model.entries.iter().filter(|e| !e.directory).count();
        let mut view = view
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(self.render_project_picker(cx))
                    .child(
                        Button::new("project-open")
                            .small()
                            .ghost()
                            .icon(Lucide::FolderPlus)
                            .tooltip("Open another project")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Pick))),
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
                                    Prompt::NewFile,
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
                                    Prompt::NewFolder,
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
                div().px_2().pb_1().child(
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
