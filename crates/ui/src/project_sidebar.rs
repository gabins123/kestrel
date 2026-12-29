//! Project and SQL file controls for the workspace sidebar.

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use uuid::Uuid;

use crate::project_files::Entry;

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
    pub connections: Vec<(Uuid, String, bool)>,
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
}

impl ProjectSidebar {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find SQL files…"));
        Self {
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
        self.prompt_input = Some(cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        }));
        self.prompt = Some(prompt);
        cx.notify();
    }

    fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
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
            .outline()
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
        let mut list = v_flex().id("project-connections").w_full().gap_1();
        if self.model.root.is_none() {
            return div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Open a folder to assign connections.")
                .into_any_element();
        }
        if self.model.connections.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("No connections are available."),
            );
        }
        for (id, name, included) in &self.model.connections {
            let id = *id;
            let label = name.clone();
            let selected = self.model.selected == Some(id);
            let included = *included;
            let mut row = h_flex()
                .w_full()
                .items_center()
                .gap_1()
                .child(
                    Button::new(format!("project-connection-{id}"))
                        .small()
                        .compact()
                        .ghost()
                        .label(label.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tooltip(label.clone())
                        .when(selected, |button| button.primary())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(if included {
                                ProjectAction::Select(id)
                            } else {
                                ProjectAction::Toggle(id)
                            });
                        })),
                )
                .child(div().flex_1());
            row = row.child(
                Button::new(format!("project-connection-toggle-{id}"))
                    .xsmall()
                    .compact()
                    .ghost()
                    .label(if included { "✓" } else { "+" })
                    .tooltip(if included {
                        format!("Remove {label} from this project")
                    } else {
                        format!("Add {label} to this project")
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ProjectAction::Toggle(id));
                    })),
            );
            list = list.child(row);
        }
        list.max_h(px(138.)).overflow_y_scroll().into_any_element()
    }

    fn render_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        let theme = cx.theme().clone();
        let is_trash = matches!(prompt, Prompt::ConfirmTrash(_));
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
                        .label(if is_trash {
                            "Move to trash"
                        } else {
                            "Continue"
                        })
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
                    .child(if self.model.root.is_some() {
                        "No SQL files found. Create a file or choose another project."
                    } else {
                        "Open a project folder to browse its SQL files."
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
            let prefix = if !folder {
                "SQL"
            } else if self.collapsed.contains(&path) {
                "▸"
            } else {
                "▾"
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
                            .cursor_pointer()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(prefix),
                            )
                            .child(div().flex_1().truncate().text_sm().child(name))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if folder {
                                    if !this.collapsed.remove(&click_path) {
                                        this.collapsed.insert(click_path.clone());
                                    }
                                    cx.notify();
                                } else {
                                    cx.emit(ProjectAction::Open(click_path.clone()));
                                }
                            })),
                    )
                    .child(
                        Button::new(("project-actions", index))
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("⋯")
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
        let root_label = self.model.root.as_ref().map_or_else(
            || "No project selected".to_string(),
            |root| root.display().to_string(),
        );
        let mut view = v_flex()
            .id("project-sidebar")
            .size_full()
            .min_h_0()
            .gap_2()
            .p_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .truncate()
                            .child("Project"),
                    )
                    .child(self.render_project_picker(cx)),
            )
            .child(
                div()
                    .w_full()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(root_label),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child("CONNECTIONS"),
                    )
                    .child(self.render_connections(cx)),
            )
            .child(div().w_full().h(px(1.)).bg(theme.border))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().text_sm().font_semibold().child("SQL Files"))
                    .child(
                        Button::new("project-new-file")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("+ SQL")
                            .disabled(self.model.root.is_none() || self.model.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_prompt(
                                    Prompt::NewFile,
                                    "queries/new_query.sql",
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("project-new-folder")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("+ Folder")
                            .disabled(self.model.root.is_none() || self.model.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_prompt(
                                    Prompt::NewFolder,
                                    "queries",
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("project-refresh")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("↻")
                            .tooltip("Refresh SQL files")
                            .disabled(self.model.root.is_none() || self.model.busy)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Refresh))),
                    ),
            );

        view = view.child(
            h_flex()
                .w_full()
                .items_center()
                .gap_1()
                .child(Input::new(&self.search).small().w_full().cleanable(true))
                .child(
                    Button::new("project-search")
                        .xsmall()
                        .compact()
                        .ghost()
                        .label("Find")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let query = this.search.read(cx).value().to_string();
                            this.query = query.clone();
                            cx.emit(ProjectAction::Search(query));
                            cx.notify();
                        })),
                ),
        );
        if self.model.root.is_some() {
            view = view.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("project-save")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("Save")
                            .disabled(self.model.busy)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Save))),
                    )
                    .child(
                        Button::new("project-save-as")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("Save As…")
                            .disabled(self.model.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_prompt(
                                    Prompt::SaveAs,
                                    "queries/query.sql",
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("project-reload")
                            .xsmall()
                            .compact()
                            .ghost()
                            .label("Reload")
                            .disabled(self.model.busy || self.model.active.is_none())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectAction::Reload))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(
                                self.model
                                    .active
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default(),
                            ),
                    ),
            );
        }
        if let Some(prompt) = self.render_prompt(cx) {
            view = view.child(prompt);
        }

        view.child(self.render_file_tree(cx))
    }
}
