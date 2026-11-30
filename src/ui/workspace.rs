//! The editor workspace: window bar, sidebars, the floating inspector and the tool dock.
//!
//! There is no document toolbar. The navigator's header holds the project menu and the one
//! sidebar toggle; the inspector's header holds Preview and Share. Hiding the sidebars hides
//! both, and the inspector then floats over the canvas while something is selected.

use super::{UiState, comments, inspector, layers, library, menu_bar, tool_icon};
use crate::editor::{AppRequest, Editor, Tool, shortcuts::Action};
use crate::theme::{self, Icon};
use egui::{
    Align, Align2, Button, Color32, Frame, Id, Layout, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, WidgetType, emath::easing, pos2, vec2,
};

const COMPACT_WIDTH: f32 = 1200.0;
const CONTROL_H: f32 = theme::CONTROL_HEIGHT;
/// Gap between the canvas edge and the floating inspector or the collapsed project bar.
const FLOAT_INSET: f32 = 10.0;
const TAB_W: f32 = 184.0;
const TAB_H: f32 = 28.0;
const PRIMARY_TOOLS: [Tool; 9] = [
    Tool::Select,
    Tool::Pen,
    Tool::Hand,
    Tool::Frame,
    Tool::Rect,
    Tool::Text,
    Tool::Comment,
    Tool::Eraser,
    Tool::Generate,
];
/// The dock keeps these when the canvas is too narrow for every primary tool; the rest move
/// into More.
const NARROW_TOOLS: [Tool; 4] = [Tool::Select, Tool::Pen, Tool::Hand, Tool::Frame];
/// Width the dock needs to show every primary tool.
const DOCK_ROOM: f32 = 480.0;
const PROMPT_W: f32 = 288.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LeftTab {
    #[default]
    Design,
    Theme,
    Assets,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RightTab {
    #[default]
    Agent,
    Style,
}

/// What the inspector's Agent tab shows: agent conversations, or every comment thread with
/// the comment settings.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AgentView {
    #[default]
    Chat,
    Comments,
}

/// The prompt for an image box drawn with the Generate tool.
struct GenerateDraft {
    node: crate::model::NodeId,
    prompt: String,
    focus: bool,
}

#[derive(Default)]
pub struct WorkspaceUi {
    left_tab: LeftTab,
    project_rename: Option<String>,
    right_tab: RightTab,
    agent_view: AgentView,
    generate: Option<GenerateDraft>,
    /// Both sidebars are hidden (⌘\). The inspector then floats over the canvas while
    /// something is selected.
    pub collapsed: bool,
    preview_tool: Option<Tool>,
    pub(super) page_id: String,
    pub search: String,
}

impl WorkspaceUi {
    pub fn show_assets(&mut self) {
        self.left_tab = LeftTab::Assets;
        self.collapsed = false;
    }

    pub(super) fn assets_open(&self) -> bool {
        self.left_tab == LeftTab::Assets && !self.collapsed
    }

    pub(super) fn show_layers(&mut self) {
        self.left_tab = LeftTab::Design;
        self.collapsed = false;
        self.search.clear();
    }

    /// Open the comment threads and their settings: the inspector's Agent tab, Comments view.
    pub fn show_comments(&mut self) {
        self.right_tab = RightTab::Agent;
        self.agent_view = AgentView::Comments;
        self.collapsed = false;
    }

    pub(super) fn ask_prompt(&mut self, node: crate::model::NodeId) {
        self.generate = Some(GenerateDraft {
            node,
            prompt: String::new(),
            focus: true,
        });
    }
}

/// The strip above everything: the traffic lights, the pinned Home tab and the open
/// project's tab. Closing the project's tab goes Home, as the Home tab does.
pub(super) fn window_bar(ui: &mut Ui, ed: &mut Editor, st: &UiState) {
    let p = theme::pal(ui);
    egui::Panel::top("window-bar")
        .exact_size(theme::WINDOW_BAR_H)
        .frame(Frame::NONE.fill(p.window))
        .show(ui, |ui| {
            let r = ui.max_rect();
            let leading = if st.native_chrome {
                theme::TRAFFIC_LIGHTS_W
            } else {
                8.0
            };
            let home = st.home.is_some();
            group(
                ui,
                Rect::from_min_max(pos2(r.left() + leading, r.top()), r.max),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if home_tab(ui, home).clicked() && !home {
                        ed.run(Action::Home);
                    }
                    if !home && project_tab(ui, project_label(ed, st)) {
                        ed.run(Action::Home);
                    }
                },
            );
            ui.painter()
                .hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.separator));
        });
}

fn home_tab(ui: &mut Ui, selected: bool) -> Response {
    let p = theme::pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, TAB_H), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, "Home"));
    tab_frame(ui, rect, selected, resp.hovered());
    let fg = if selected || resp.hovered() {
        p.text
    } else {
        p.icon_muted
    };
    let glyph = Rect::from_center_size(rect.center(), egui::Vec2::splat(theme::TOOL_GLYPH));
    theme::paint_icon(ui.painter(), glyph, Icon::Dashboard, fg);
    resp.on_hover_text("Home")
}

/// The open project's tab. Returns whether its close button was clicked.
fn project_tab(ui: &mut Ui, name: &str) -> bool {
    let p = theme::pal(ui);
    let width = TAB_W.min(ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, TAB_H), Sense::hover());
    tab_frame(ui, rect, true, false);
    let close = Rect::from_center_size(
        pos2(rect.right() - 4.0 - 9.0, rect.center().y),
        egui::Vec2::splat(18.0),
    );
    let label = one_line(
        ui,
        name,
        egui::FontId::proportional(theme::CONTROL_LABEL),
        p.text,
        close.left() - rect.left() - 14.0,
    );
    ui.painter().galley(
        pos2(rect.left() + 10.0, rect.center().y - label.size().y / 2.0),
        label,
        p.text,
    );
    let x = ui.interact(close, resp.id.with("close"), Sense::click());
    x.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Close tab"));
    if x.hovered() {
        ui.painter()
            .rect_filled(close, theme::CONTROL_RADIUS, p.hover);
    }
    let glyph = Rect::from_center_size(close.center(), egui::Vec2::splat(10.0));
    theme::paint_icon(
        ui.painter(),
        glyph,
        Icon::Close,
        if x.hovered() { p.text } else { p.icon_muted },
    );
    resp.on_hover_text(name);
    x.on_hover_text("Close tab").clicked()
}

fn tab_frame(ui: &Ui, rect: Rect, selected: bool, hovered: bool) {
    let p = theme::pal(ui);
    if selected {
        ui.painter()
            .rect_filled(rect, theme::TRACK_RADIUS, p.control);
        ui.painter().rect_stroke(
            rect,
            theme::TRACK_RADIUS,
            Stroke::new(1.0, p.control_border),
            StrokeKind::Inside,
        );
    } else if hovered && !touch_active(ui) {
        ui.painter().rect_filled(rect, theme::TRACK_RADIUS, p.hover);
    }
}

/// Lay out text on one line, cut off with an ellipsis at `width`.
fn one_line(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

fn project_label<'a>(ed: &'a Editor, st: &'a UiState) -> &'a str {
    if st.project_name.is_empty() {
        &ed.doc.name
    } else {
        &st.project_name
    }
}

pub(super) fn panels(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) -> Rect {
    let p = theme::pal(ui);
    let width = ui.available_width();
    let compact = width < COMPACT_WIDTH;

    let mut left_open = !st.workspace.collapsed;
    let left = egui::Panel::left(Id::new(("workspace-left", compact)))
        .resizable(true)
        .default_size(if compact { 210.0 } else { 256.0 })
        .size_range(180.0..=(width * 0.30).clamp(210.0, 400.0))
        .frame(
            Frame::NONE
                .fill(p.sidebar)
                .inner_margin(theme::SIDEBAR_INSET),
        );
    sidebar(left, ui, &mut left_open, st.reduced_motion, |ui| {
        vertical_rule(
            ui,
            ui.max_rect().right() + f32::from(theme::SIDEBAR_INSET) - 0.5,
        );
        left_sidebar(ui, ed, st, compact);
    });

    // A click on empty canvas brings up the page's styles. With the sidebars hidden it only
    // clears the selection, which hides the floating inspector.
    if std::mem::take(&mut ed.page_clicked) && !st.workspace.collapsed {
        st.workspace.right_tab = RightTab::Style;
    }
    // The inspector follows the navigator: they hide and come back together.
    let mut right_open = !st.workspace.collapsed;
    let right = egui::Panel::right(Id::new(("workspace-right", compact)))
        .resizable(true)
        .default_size(if compact { 232.0 } else { 312.0 })
        .size_range(220.0..=(width * 0.32).clamp(232.0, 420.0))
        .frame(
            Frame::NONE
                .fill(p.inspector)
                .inner_margin(theme::SIDEBAR_INSET),
        );
    sidebar(right, ui, &mut right_open, st.reduced_motion, |ui| {
        vertical_rule(
            ui,
            ui.max_rect().left() - f32::from(theme::SIDEBAR_INSET) + 0.5,
        );
        right_sidebar(ui, ed, st);
    });
    st.workspace.collapsed = !left_open || !right_open;
    ui.available_rect_before_wrap()
}

/// With the sidebars hidden: a small bar at the canvas's top left with the sidebar toggle
/// and the project menu, and the inspector floating at the top right while something is
/// selected.
pub(super) fn floating(ctx: &egui::Context, ed: &mut Editor, st: &mut UiState, canvas: Rect) {
    if !st.workspace.collapsed {
        return;
    }
    egui::Area::new(Id::new("workspace-project-bar"))
        .fixed_pos(canvas.left_top() + egui::Vec2::splat(FLOAT_INSET))
        .show(ctx, |ui| {
            float_frame(ui).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::ROW_GAP;
                    if icon_control(
                        ui,
                        Icon::Sidebar,
                        "Show sidebars",
                        false,
                        false,
                        st.reduced_motion,
                    )
                    .clicked()
                    {
                        st.workspace.collapsed = false;
                    }
                    let name = project_label(ed, st).to_owned();
                    let font = theme::semibold(theme::TOOLBAR_LABEL);
                    let text_w = one_line(ui, &name, font, Color32::WHITE, 200.0).size().x;
                    let doc = project_button(ui, &name, None, text_w + 8.0 + 6.0 + 16.0 + 6.0);
                    project_menu(&doc, ed, st);
                });
            });
        });
    if ed.selection.is_empty() {
        return;
    }
    let width = if ctx.content_rect().width() < COMPACT_WIDTH {
        232.0
    } else {
        312.0
    };
    let inset = f32::from(theme::SIDEBAR_INSET);
    let height = (canvas.height() - 2.0 * FLOAT_INSET).max(200.0);
    egui::Area::new(Id::new("workspace-floating-inspector"))
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(canvas.right_top() + vec2(-FLOAT_INSET, FLOAT_INSET))
        .show(ctx, |ui| {
            float_frame(ui).show(ui, |ui| {
                let size = vec2(width - 2.0 * inset, height - 2.0 * inset);
                ui.set_min_size(size);
                ui.set_max_size(size);
                right_sidebar(ui, ed, st);
            });
        });
}

fn float_frame(ui: &Ui) -> Frame {
    let p = theme::pal(ui);
    Frame::NONE
        .fill(p.inspector)
        .stroke(Stroke::new(1.0, p.separator))
        .corner_radius(theme::PANEL_RADIUS)
        .shadow(ui.style().visuals.popup_shadow)
        .inner_margin(theme::SIDEBAR_INSET)
}

/// The project's name over its save state, with a menu. Without a state it is one line, as in
/// the collapsed project bar.
fn project_button(ui: &mut Ui, name: &str, state: Option<&str>, width: f32) -> Response {
    let p = theme::pal(ui);
    let height = if state.is_some() { 40.0 } else { CONTROL_H };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(width, height),
        if state.is_some() {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name));
    if !touch_active(ui) && (resp.hovered() || resp.has_focus()) {
        ui.painter()
            .rect_filled(rect, theme::CONTROL_RADIUS, p.hover);
    }
    let chevron = Rect::from_center_size(
        pos2(
            rect.right() - 6.0 - theme::TOOL_GLYPH / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(theme::TOOL_GLYPH),
    );
    theme::paint_icon(ui.painter(), chevron, Icon::ChevronDown, p.icon_muted);
    let text_w = chevron.left() - rect.left() - 8.0 - 4.0;
    let name_size = if state.is_some() {
        theme::DOCUMENT_TITLE - 1.0
    } else {
        theme::TOOLBAR_LABEL
    };
    let title = one_line(ui, name, theme::semibold(name_size), p.text, text_w);
    let Some(state) = state else {
        ui.painter().galley(
            pos2(rect.left() + 8.0, rect.center().y - title.size().y / 2.0),
            title,
            p.text,
        );
        return resp.on_hover_text(name);
    };
    let sub = one_line(
        ui,
        state,
        egui::FontId::proportional(theme::SECONDARY),
        p.tertiary,
        text_w - 11.0,
    );
    let top = rect.center().y - (title.size().y + 1.0 + sub.size().y) / 2.0;
    let sub_y = top + title.size().y + 1.0;
    ui.painter()
        .galley(pos2(rect.left() + 8.0, top), title, p.text);
    ui.painter().circle_filled(
        pos2(rect.left() + 11.0, sub_y + sub.size().y / 2.0),
        3.0,
        Color32::from_rgb(72, 177, 96),
    );
    ui.painter()
        .galley(pos2(rect.left() + 19.0, sub_y), sub, p.tertiary);
    resp.on_hover_text(name)
}

fn project_menu(button: &Response, ed: &mut Editor, st: &UiState) {
    egui::Popup::menu(button).show(|ui| {
        for (label, action) in [
            ("Open project…", Action::Open),
            ("Save", Action::Save),
            ("Save a copy…", Action::SaveAs),
            ("Keyboard shortcuts", Action::ToggleHelp),
        ] {
            super::menu_item(ui, ed, label, action);
        }
        ui.separator();
        for i in 0..ed.pages.len() {
            if ui
                .selectable_label(ed.active_page == i, &ed.pages[i].name)
                .clicked()
            {
                ed.switch_page(i);
                ui.close();
            }
        }
        if !st.native_chrome {
            ui.separator();
            menu_bar(ui, ed);
        }
    });
}

fn left_header(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::ROW_GAP;
        let name = project_label(ed, st).to_owned();
        let state = if st.save_state.is_empty() {
            "Local".to_owned()
        } else {
            st.save_state.clone()
        };
        let width = ui.available_width() - CONTROL_H - theme::ROW_GAP;
        if let Some(rename) = &mut st.workspace.project_rename {
            let response = ui.add_sized(
                vec2(width, 40.0),
                egui::TextEdit::singleline(rename)
                    .hint_text("Project name")
                    .id_source("project-rename"),
            );
            let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
            if let Some(save) = super::finish_rename(ui, &response, escape) {
                let rename = st.workspace.project_rename.take().unwrap();
                let rename = rename.trim();
                if save && !rename.is_empty() && rename != name {
                    ed.requests
                        .push(AppRequest::RenameProject(rename.to_owned()));
                }
            }
        } else {
            let doc = project_button(ui, &name, Some(&state), width);
            let split = doc.rect.right() - theme::TOOL_GLYPH - 12.0;
            let title = Rect::from_min_max(doc.rect.min, pos2(split, doc.rect.bottom()));
            let chevron = Rect::from_min_max(pos2(split, doc.rect.top()), doc.rect.max);
            let title = ui.interact(title, doc.id.with("title"), Sense::click());
            if ed.project_dir.is_some()
                && title
                    .on_hover_text("Double-click to rename project")
                    .double_clicked()
            {
                st.workspace.project_rename = Some(name);
                ui.ctx().request_repaint();
            }
            let menu = ui.interact(chevron, doc.id.with("menu"), Sense::click());
            menu.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Project menu"));
            project_menu(&menu, ed, st);
        }
        if icon_control(
            ui,
            Icon::Sidebar,
            "Hide sidebars",
            false,
            false,
            st.reduced_motion,
        )
        .clicked()
        {
            st.workspace.collapsed = true;
        }
    });
    ui.add_space(theme::SECTION_GAP);
    horizontal_rule(ui);
    ui.add_space(theme::SECTION_GAP);
}

fn start_preview(ed: &mut Editor, st: &mut UiState) {
    let selected = ed
        .selection
        .first()
        .and_then(|&id| super::prototype::frame_for(&ed.doc, id));
    let designated = ed.doc.root.iter().copied().filter(|&id| {
        ed.doc
            .get(id)
            .and_then(|node| node.prototype.as_ref())
            .is_some_and(|flow| flow.flow_start)
    });
    st.player = designated
        .chain(selected)
        .chain(ed.doc.root.iter().copied())
        .find_map(|id| super::prototype::Player::new(&ed.doc, id));
    if st.player.is_some() {
        st.preview = true;
        return;
    }
    st.workspace.preview_tool = Some(ed.tool);
    ed.run(Action::Tool(Tool::Hand));
    st.preview = true;
}

fn sidebar(
    panel: egui::Panel,
    ui: &mut Ui,
    open: &mut bool,
    reduced: bool,
    draw: impl FnOnce(&mut Ui),
) {
    if reduced || ui.style().animation_time == 0.0 {
        if *open {
            panel.show(ui, draw);
        } else {
            ui.skip_ahead_auto_ids(1);
        }
    } else {
        panel.show_collapsible(ui, open, draw);
    }
}

fn vertical_rule(ui: &Ui, x: f32) {
    let rect = ui.max_rect().expand(f32::from(theme::SIDEBAR_INSET));
    ui.painter()
        .with_clip_rect(rect.intersect(ui.ctx().content_rect()))
        .vline(
            x,
            rect.y_range(),
            Stroke::new(1.0, theme::pal(ui).separator),
        );
}

fn horizontal_rule(ui: &mut Ui) {
    let rect = ui.available_rect_before_wrap();
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        Stroke::new(1.0, theme::pal(ui).separator),
    );
    ui.add_space(1.0);
}

fn group(ui: &mut Ui, rect: Rect, layout: Layout, draw: impl FnOnce(&mut Ui)) {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = theme::ICON_GAP;
    child.spacing_mut().button_padding.x = f32::from(theme::BUTTON_INSET);
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    draw(&mut child);
}

fn left_sidebar(ui: &mut Ui, ed: &mut Editor, st: &mut UiState, compact: bool) {
    left_header(ui, ed, st);
    let mut tab = st.workspace.left_tab as usize;
    segments(
        ui,
        "navigator-tabs",
        &mut tab,
        &["Design", "Theme", "Assets"],
        st.reduced_motion,
    );
    st.workspace.left_tab = [LeftTab::Design, LeftTab::Theme, LeftTab::Assets][tab];
    ui.add_space(theme::SECTION_GAP);
    horizontal_rule(ui);
    ui.add_space(theme::SECTION_GAP);

    let content = ui.available_rect_before_wrap();
    let footer = Rect::from_min_max(
        pos2(content.left(), content.bottom() - CONTROL_H),
        content.max,
    );
    let mut body = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                content.min,
                pos2(content.right(), footer.top() - theme::SECTION_GAP),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    body.set_clip_rect(body.max_rect().intersect(ui.clip_rect()));
    match st.workspace.left_tab {
        LeftTab::Design => {
            let hint = if compact {
                "Search"
            } else {
                "Search pages and layers"
            };
            search_field(&mut body, &mut st.workspace.search, hint);
            body.add_space(theme::SECTION_GAP);
            layers(&mut body, ed, st, compact);
        }
        LeftTab::Theme => inspector::tokens_panel(&mut body, ed),
        LeftTab::Assets => library::panel(&mut body, ed, st),
    }
    group(ui, footer, Layout::left_to_right(Align::Center), |ui| {
        let p = theme::pal(ui);
        ui.painter().hline(
            footer.x_range(),
            footer.top() + 0.5,
            Stroke::new(1.0, p.separator),
        );
        let button = ui
            .add_enabled_ui(ed.project_dir.is_some(), |ui| {
                ui.add(
                    button_with_icon(
                        ui,
                        Icon::Folder,
                        RichText::new("Project files").color(p.secondary),
                    )
                    .frame(false)
                    .min_size(vec2(0.0, CONTROL_H)),
                )
            })
            .inner
            .on_disabled_hover_text("Project files are available after saving a project");
        if button.clicked()
            && let Some(dir) = &ed.project_dir
        {
            ed.requests.push(AppRequest::OpenFile(dir.clone()));
        }
    });
}

pub(super) fn search_field(ui: &mut Ui, query: &mut String, hint: &str) {
    let p = theme::pal(ui);
    Frame::NONE
        .fill(p.field)
        .stroke(Stroke::new(1.0, p.control_border))
        .corner_radius(theme::CONTROL_RADIUS)
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::BUTTON_ICON_GAP;
                let r = ui
                    .allocate_exact_size(vec2(theme::TOOL_GLYPH, CONTROL_H - 8.0), Sense::hover())
                    .0;
                theme::paint_icon(ui.painter(), r, Icon::Search, p.icon_muted);
                let edit = ui.add(
                    egui::TextEdit::singleline(query)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE),
                );
                if edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    query.clear();
                    edit.surrender_focus();
                }
            });
        });
}

fn right_sidebar(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    let mut tab = st.workspace.right_tab as usize;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::ROW_GAP;
        ui.scope(|ui| {
            ui.set_max_width(112.0);
            segments(
                ui,
                "inspector-tabs",
                &mut tab,
                &["Agent", "Style"],
                st.reduced_motion,
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let share = ui.add(
                button_with_icon(ui, Icon::Share, RichText::new("Share"))
                    .min_size(vec2(0.0, CONTROL_H)),
            );
            egui::Popup::menu(&share).show(|ui| {
                super::menu_item(ui, ed, "Save a copy…", Action::SaveAs);
                super::menu_item(ui, ed, "Copy as PNG", Action::CopyAsPng);
                super::menu_item(ui, ed, "Copy as SVG", Action::CopyAsSvg);
                if let Some(path) = &ed.project_dir
                    && ui.button("Copy local project path").clicked()
                {
                    ui.ctx().copy_text(path.to_string_lossy().into_owned());
                    ed.status = "Copied project path".into();
                    ui.close();
                }
            });
            if icon_control(ui, Icon::Play, "Preview", false, false, st.reduced_motion).clicked() {
                start_preview(ed, st);
                ui.ctx().request_repaint();
            }
        });
    });
    st.workspace.right_tab = [RightTab::Agent, RightTab::Style][tab];
    ui.add_space(theme::SECTION_GAP);
    horizontal_rule(ui);
    ui.add_space(theme::SECTION_GAP);
    match st.workspace.right_tab {
        RightTab::Agent => {
            let mut view = st.workspace.agent_view as usize;
            segments(
                ui,
                "agent-view",
                &mut view,
                &["Chat", "Comments"],
                st.reduced_motion,
            );
            st.workspace.agent_view = [AgentView::Chat, AgentView::Comments][view];
            ui.add_space(theme::SECTION_GAP);
            match st.workspace.agent_view {
                AgentView::Chat => comments::agent_panel(ui, ed, &mut st.comments),
                AgentView::Comments => comments::panel(ui, ed, &mut st.comments),
            }
        }
        RightTab::Style => inspector::panel(ui, ed, st),
    }
}

/// The prompt card under a box drawn with the Generate tool. No image model is connected
/// yet, so Generate stays off and the box remains a placeholder.
pub(super) fn generate_prompt(
    ctx: &egui::Context,
    ed: &mut Editor,
    st: &mut UiState,
    canvas: Rect,
) {
    let Some(draft) = &mut st.workspace.generate else {
        return;
    };
    let Some(world) = ed.doc.world_rect(draft.node) else {
        st.workspace.generate = None;
        return;
    };
    let screen = |x: f64, y: f64| {
        let s = ed.camera.world_to_screen(crate::geom::v2(x, y));
        canvas.min + vec2(s.x as f32, s.y as f32)
    };
    let top = screen(world.x, world.y);
    let bottom = screen(world.x + world.w, world.y + world.h);
    let width = PROMPT_W.min((canvas.width() - 2.0 * FLOAT_INSET).max(1.0));
    let half = (width / 2.0 + FLOAT_INSET).min(canvas.width() / 2.0);
    let travel = (canvas.width() / 2.0 - half).max(0.0);
    let x =
        canvas.center().x + ((top.x + bottom.x) / 2.0 - canvas.center().x).clamp(-travel, travel);
    let y = (bottom.y + 8.0).min(canvas.bottom() - 220.0);
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Area::new(Id::new("workspace-generate-prompt"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            let p = theme::pal(ui);
            float_frame(ui).show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = theme::ROW_GAP + 2.0;
                ui.horizontal(|ui| {
                    let r = ui
                        .allocate_exact_size(egui::Vec2::splat(theme::TOOL_GLYPH), Sense::hover())
                        .0;
                    theme::paint_icon(ui.painter(), r, Icon::ImageAi, p.icon);
                    ui.label(super::title_text("Generate image"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{:.0} × {:.0}",
                                world.w.round(),
                                world.h.round()
                            ))
                            .size(theme::SECONDARY)
                            .color(p.tertiary),
                        );
                    });
                });
                let edit = ui.add(
                    egui::TextEdit::multiline(&mut draft.prompt)
                        .hint_text("Describe the image you want")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut draft.focus) {
                    edit.request_focus();
                }
                ui.label(
                    RichText::new(
                        "No image model is connected yet, so the box stays a placeholder.",
                    )
                    .size(theme::SECONDARY)
                    .color(p.tertiary),
                );
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled(false, Button::new("Generate"))
                            .on_disabled_hover_text("Connect an image model to generate images");
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            });
        });
    if close {
        st.workspace.generate = None;
    }
}

#[derive(Clone, Copy)]
struct TabMotion {
    start: f64,
    from: f32,
    to: usize,
}

impl TabMotion {
    const SECONDS: f64 = 0.22;

    fn position(self, now: f64) -> Option<f32> {
        let t = ((now - self.start) / Self::SECONDS).clamp(0.0, 1.0) as f32;
        (t < 1.0).then(|| egui::lerp(self.from..=self.to as f32, easing::cubic_in_out(t)))
    }
}

fn segments(ui: &mut Ui, key: &str, selected: &mut usize, labels: &[&str], reduced: bool) {
    let p = theme::pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover());
    let inside = rect.shrink(theme::TAB_INSET);
    let width = inside.width() / labels.len() as f32;
    let cell = |i: f32| {
        Rect::from_min_size(
            inside.min + vec2(width * i, 0.0),
            vec2(width, inside.height()),
        )
    };
    let id = ui.id().with(key);
    let time = ui.input(|i| i.time);
    ui.painter()
        .rect_filled(rect, theme::TRACK_RADIUS, p.control);
    let mut motion = ui
        .data(|d| d.get_temp::<TabMotion>(id))
        .filter(|m| !reduced && m.to == *selected);
    for (index, label) in labels.iter().enumerate() {
        let resp = ui.interact(cell(index as f32), id.with(index), Sense::click());
        resp.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                true,
                *selected == index,
                *label,
            )
        });
        if *selected != index && resp.clicked() {
            let from = motion
                .and_then(|m| m.position(time))
                .unwrap_or(*selected as f32);
            *selected = index;
            motion =
                (!reduced && resp.clicked_by(egui::PointerButton::Primary)).then_some(TabMotion {
                    start: time,
                    from,
                    to: index,
                });
        }
        if !touch_active(ui) && resp.hovered() && index != *selected {
            ui.painter()
                .rect_filled(cell(index as f32).shrink(1.0), theme::THUMB_RADIUS, p.hover);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(
                cell(index as f32).shrink(1.0),
                theme::THUMB_RADIUS,
                Stroke::new(1.0, p.focus),
                StrokeKind::Outside,
            );
        }
    }
    let pos = motion.and_then(|m| m.position(time));
    ui.data_mut(|d| {
        if let Some(m) = motion.filter(|_| pos.is_some()) {
            d.insert_temp(id, m);
        } else {
            d.remove::<TabMotion>(id);
        }
    });
    if pos.is_some() {
        ui.ctx().request_repaint();
    }
    let active = cell(pos.unwrap_or(*selected as f32)).shrink(1.0);
    ui.painter()
        .rect_filled(active, theme::THUMB_RADIUS, p.inspector);
    ui.painter().rect_stroke(
        active,
        theme::THUMB_RADIUS,
        Stroke::new(1.0, p.control_border),
        StrokeKind::Inside,
    );
    for (index, label) in labels.iter().enumerate() {
        let fg = if index == *selected {
            p.text
        } else {
            p.secondary
        };
        ui.painter().text(
            cell(index as f32).center(),
            Align2::CENTER_CENTER,
            label,
            if index == *selected {
                theme::semibold(theme::CONTROL_LABEL)
            } else {
                egui::FontId::proportional(theme::CONTROL_LABEL)
            },
            fg,
        );
    }
}

fn touch_active(ui: &Ui) -> bool {
    ui.input(|i| i.any_touches())
}

fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).font(theme::semibold(theme::TOOLBAR_LABEL))
}

fn button_with_icon(ui: &Ui, icon: Icon, label: RichText) -> Button<'static> {
    Button::new((theme::icon_image(ui.ctx(), icon, theme::TOOL_GLYPH), label))
        .image_tint_follows_text_color(true)
}

pub(super) fn disclosure_button(ui: &Ui, label: RichText) -> Button<'static> {
    Button::new((
        label,
        theme::icon_image(ui.ctx(), Icon::ChevronDown, theme::TOOL_GLYPH),
    ))
    .image_tint_follows_text_color(true)
}

fn icon_control(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    framed: bool,
    reduced: bool,
) -> Response {
    let p = theme::pal(ui);
    let (rect, reply) = ui.allocate_exact_size(vec2(CONTROL_H, CONTROL_H), Sense::click());
    reply
        .widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), selected, label));
    let down = reply.is_pointer_button_down_on();
    let duration = if reduced || down || ui.style().animation_time == 0.0 {
        0.0
    } else {
        0.10
    };
    let press = ui.ctx().animate_bool_with_time_and_easing(
        reply.id.with("press"),
        down,
        duration,
        easing::cubic_out,
    );
    let base = if selected {
        p.primary
    } else if framed {
        p.control
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, theme::CONTROL_RADIUS, base);
    if !touch_active(ui) && (reply.hovered() || reply.has_focus()) {
        ui.painter()
            .rect_filled(rect, theme::CONTROL_RADIUS, p.hover);
    }
    if press > 0.0 {
        ui.painter()
            .rect_filled(rect, theme::CONTROL_RADIUS, p.pressed.gamma_multiply(press));
    }
    if framed || reply.has_focus() {
        ui.painter().rect_stroke(
            rect,
            theme::CONTROL_RADIUS,
            Stroke::new(
                1.0,
                if reply.has_focus() {
                    p.focus
                } else {
                    p.control_border
                },
            ),
            StrokeKind::Inside,
        );
    }
    let fg = if selected {
        p.primary_text
    } else if !ui.is_enabled() {
        p.tertiary
    } else if reply.hovered() {
        p.text
    } else {
        p.icon
    };
    let glyph = Rect::from_center_size(rect.center(), egui::Vec2::splat(theme::TOOL_GLYPH));
    theme::paint_icon(ui.painter(), glyph, icon, fg);
    reply.on_hover_text(label)
}

fn tool_control(ui: &mut Ui, ed: &mut Editor, tool: Tool, framed: bool, reduced: bool) {
    let label = format!("{} ({})", tool.label(), tool.shortcut());
    if icon_control(
        ui,
        tool_icon(tool),
        &label,
        ed.tool == tool,
        framed,
        reduced,
    )
    .clicked()
    {
        ed.run(Action::Tool(tool));
    }
}

fn tool_menu_item(ui: &mut Ui, ed: &mut Editor, tool: Tool) {
    let action = Action::Tool(tool);
    if ui
        .add(
            button_with_icon(ui, tool_icon(tool), RichText::new(tool.label()))
                .frame_when_inactive(false)
                .shortcut_text(super::shortcuts::chord_text(action)),
        )
        .clicked()
    {
        ed.run(action);
        ui.close();
    }
}

fn zoom_control(ui: &mut Ui, ed: &mut Editor, light_canvas: &mut bool) {
    let zoom = ui
        .add(
            disclosure_button(ui, title(format!("{:.0}%", ed.camera.zoom * 100.0)))
                .frame(false)
                .min_size(vec2(65.0, CONTROL_H)),
        )
        .on_hover_text("Canvas zoom");
    egui::Popup::menu(&zoom).show(|ui| {
        for (label, action) in [
            ("Zoom in", Action::ZoomIn),
            ("Zoom out", Action::ZoomOut),
            ("Zoom to 100%", Action::Zoom100),
            ("Zoom to fit", Action::ZoomFit),
            ("Zoom to selection", Action::ZoomSelection),
        ] {
            super::menu_item(ui, ed, label, action);
        }
        ui.separator();
        if ui.checkbox(light_canvas, "Light canvas").changed() {
            ui.close();
        }
    });
}

pub(super) fn toolbar(ctx: &egui::Context, ed: &mut Editor, st: &mut UiState, canvas: Rect) {
    let roomy = canvas.width() >= DOCK_ROOM;
    let docked =
        |tool: Tool| PRIMARY_TOOLS.contains(&tool) && (roomy || NARROW_TOOLS.contains(&tool));
    egui::Area::new(Id::new("workspace-tools"))
        .fade_in(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(canvas.center().x, canvas.bottom() - 21.0))
        .show(ctx, |ui| {
            let p = theme::pal(ui);
            Frame::NONE
                .fill(p.popover)
                .stroke(Stroke::new(1.0, p.separator))
                .corner_radius(theme::PANEL_RADIUS)
                .inner_margin(theme::SIDEBAR_INSET)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = theme::ROW_GAP;
                        for tool in PRIMARY_TOOLS {
                            if docked(tool) {
                                tool_control(ui, ed, tool, false, st.reduced_motion);
                            }
                        }
                        let extra = icon_control(
                            ui,
                            Icon::More,
                            "More tools",
                            !docked(ed.tool),
                            false,
                            st.reduced_motion,
                        );
                        egui::Popup::menu(&extra).show(|ui| {
                            for tool in Tool::ALL {
                                if !docked(tool) {
                                    tool_menu_item(ui, ed, tool);
                                }
                            }
                        });
                        let (r, _) = ui.allocate_exact_size(vec2(1.0, CONTROL_H), Sense::hover());
                        ui.painter().vline(
                            r.center().x,
                            r.y_range().shrink(2.0),
                            Stroke::new(1.0, p.separator),
                        );
                        zoom_control(ui, ed, &mut st.light_canvas);
                    });
                });
        });
}

pub(super) fn preview_controls(
    ctx: &egui::Context,
    canvas: Rect,
    ed: &mut Editor,
    st: &mut UiState,
) {
    egui::Area::new(Id::new("workspace-preview"))
        .fade_in(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(canvas.center().x, canvas.bottom() - 21.0))
        .show(ctx, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Exit preview").on_hover_text("Escape").clicked() {
                        st.preview = false;
                    }
                    if let Some(player) = &mut st.player {
                        if ui.button("Restart").clicked() {
                            player.restart(ctx.input(|i| i.time));
                        }
                    } else {
                        zoom_control(ui, ed, &mut st.light_canvas);
                    }
                });
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.preview = false;
    }
    if !st.preview {
        st.player = None;
        if let Some(tool) = st.workspace.preview_tool.take() {
            ed.run(Action::Tool(tool));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigator_slide_reverses_and_respects_reduced_motion() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut ed = Editor::default();
        let mut st = UiState::default();
        let mut x = |time, st: &mut UiState| {
            let mut layout = crate::render::frame::layout(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
                    time: Some(time),
                    ..Default::default()
                },
                &mut ed,
                st,
            );
            layout.output.textures_delta.clear();
            layout.canvas.left()
        };
        let open = x(0.0, &mut st);
        assert!(open > 240.0);
        st.workspace.collapsed = true;
        x(0.016, &mut st);
        let closing = x(0.09, &mut st);
        assert!(closing > 0.0 && closing < open, "closing x = {closing}");
        st.workspace.collapsed = false;
        let reversing = x(0.106, &mut st);
        assert!(
            reversing > 0.0 && reversing < open,
            "reversing x = {reversing}"
        );
        assert_eq!(x(0.40, &mut st), open);
        st.reduced_motion = true;
        st.workspace.collapsed = true;
        assert_eq!(x(0.416, &mut st), 0.0);
    }

    fn frame(ed: &mut Editor, st: &mut UiState, ctx: &egui::Context, time: f64) -> Rect {
        let mut layout = crate::render::frame::layout(
            ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))),
                time: Some(time),
                ..Default::default()
            },
            ed,
            st,
        );
        layout.output.textures_delta.clear();
        layout.canvas
    }

    fn shown(ctx: &egui::Context, id: &str) -> bool {
        ctx.memory(|m| {
            m.areas()
                .visible_last_frame(&egui::LayerId::new(egui::Order::Middle, Id::new(id)))
        })
    }

    #[test]
    fn hiding_the_sidebars_floats_the_inspector_only_while_something_is_selected() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut ed = crate::demo::showcase();
        let mut st = UiState {
            reduced_motion: true,
            ..Default::default()
        };
        let docked = frame(&mut ed, &mut st, &ctx, 0.0);
        assert!(
            docked.left() > 200.0 && docked.right() < 1240.0,
            "{docked:?}"
        );
        assert!(!shown(&ctx, "workspace-floating-inspector"));

        // Hidden with a layer selected: both sidebars go, the inspector floats.
        ed.selection = vec![ed.doc.children(None)[0]];
        st.workspace.collapsed = true;
        let canvas = frame(&mut ed, &mut st, &ctx, 0.016);
        assert_eq!(canvas.left(), 0.0);
        assert_eq!(canvas.right(), 1440.0);
        frame(&mut ed, &mut st, &ctx, 0.032);
        assert!(shown(&ctx, "workspace-floating-inspector"));
        assert!(shown(&ctx, "workspace-project-bar"));

        // A click on the empty page clears the selection, which hides the inspector too.
        ed.selection.clear();
        ed.page_clicked = true;
        frame(&mut ed, &mut st, &ctx, 0.048);
        frame(&mut ed, &mut st, &ctx, 0.064);
        assert!(!shown(&ctx, "workspace-floating-inspector"));
        assert!(st.workspace.collapsed);

        // Showing the sidebars brings both back docked.
        st.workspace.collapsed = false;
        let canvas = frame(&mut ed, &mut st, &ctx, 0.080);
        assert_eq!(canvas, docked);
        frame(&mut ed, &mut st, &ctx, 0.096);
        assert!(!shown(&ctx, "workspace-project-bar"));
    }

    #[test]
    fn a_generate_box_keeps_its_prompt_open_until_the_box_is_deleted() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut ed = crate::demo::showcase();
        let mut st = UiState::default();
        let prompt = || {
            ctx.memory(|m| {
                m.areas().visible_last_frame(&egui::LayerId::new(
                    egui::Order::Foreground,
                    Id::new("workspace-generate-prompt"),
                ))
            })
        };
        frame(&mut ed, &mut st, &ctx, 0.0);
        ed.run(Action::Tool(Tool::Generate));
        let at = crate::geom::v2(640.0, 400.0);
        for e in [
            crate::editor::InputEvent::PointerDown {
                pos: at,
                button: crate::editor::Button::Primary,
                pressure: None,
                time_ms: 0.0,
            },
            crate::editor::InputEvent::PointerUp {
                pos: at,
                button: crate::editor::Button::Primary,
                time_ms: 40.0,
            },
        ] {
            ed.handle(e);
        }
        frame(&mut ed, &mut st, &ctx, 0.016);
        frame(&mut ed, &mut st, &ctx, 0.032);
        assert!(prompt());

        // Deleting the box closes its prompt.
        ed.run(Action::Delete);
        frame(&mut ed, &mut st, &ctx, 0.048);
        frame(&mut ed, &mut st, &ctx, 0.064);
        assert!(!prompt());
        assert!(st.workspace.generate.is_none());
    }

    #[test]
    fn comments_moved_from_the_navigator_into_the_agent_tab() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut ed = crate::demo::showcase();
        let mut st = UiState::default();
        st.workspace.right_tab = RightTab::Agent;
        st.workspace.agent_view = AgentView::Comments;
        // The Comments view draws the thread list and its settings without panicking.
        frame(&mut ed, &mut st, &ctx, 0.0);
        frame(&mut ed, &mut st, &ctx, 0.016);
        assert!(st.workspace.agent_view == AgentView::Comments);
    }
}
