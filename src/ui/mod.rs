//! egui chrome: menu bar, layers panel, design (properties) panel, floating toolbar, and the
//! projects home screen.

pub mod comments;
pub mod home;
pub mod inspector;
pub mod library;
pub mod pages;
pub mod palette;
pub mod prototype;
pub mod video;

pub mod workspace;

use crate::editor::shortcuts::{self, Action};
use crate::editor::{Editor, Tool};
use crate::model::{Color, NodeId, NodeKind};
use crate::theme::{self, Icon};
use egui::{Align2, Color32, RichText, Ui};
use std::collections::HashSet;

#[derive(Default)]
pub struct UiState {
    pub collapsed: HashSet<NodeId>,
    pub renaming: Option<(NodeId, String)>,
    pub show_help: bool,
    pub show_grid_off: bool,
    /// Export settings (inspector Export section).
    pub export: crate::io::export::Spec,
    /// Video recording (Style panel Video section).
    pub video: crate::io::video::VideoUi,
    /// The window has native chrome: a system menu bar (so no egui menu) and traffic lights
    /// inset into the toolbar / sidebar.
    pub native_chrome: bool,
    /// The sidebar sits over an NSVisualEffectView, so paint it transparent.
    pub translucent_sidebar: bool,
    /// When set, the projects home screen is shown instead of the editor.
    pub home: Option<home::HomeView>,
    /// Name of the open project (shown in the toolbar).
    pub project_name: String,
    /// Autosave state for the toolbar subtitle, e.g. "Saved" or "Saving…".
    pub save_state: String,
    pub pages: pages::PagesUi,
    pub library: library::LibraryUi,
    /// Left sidebar shows the library instead of the layers.
    pub comments: comments::CommentsUi,
    pub palette: palette::PaletteUi,
    pub preview: bool,
    pub player: Option<prototype::Player>,
    pub prototype_state: usize,
    pub light_canvas: bool,
    pub reduced_motion: bool,
    pub workspace: workspace::WorkspaceUi,
    /// Layer being dragged in the layers panel, and where it would drop.
    pub layer_drag: Option<(NodeId, Option<LayerDrop>)>,
    /// Row rects of the last layers-panel frame (for drop targeting).
    pub layer_rows: Vec<(NodeId, egui::Rect, usize)>,
    pub options: crate::options::Options,
    pub options_dirty: bool,
}

impl UiState {
    pub(crate) fn uses_light_canvas(&self, ctx: &egui::Context) -> bool {
        self.light_canvas || ctx.theme() == egui::Theme::Light
    }
}

/// Where a dragged layer lands relative to a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayerDrop {
    /// Above the row (in front of it in paint order).
    Above(NodeId),
    Below(NodeId),
    /// Inside a frame or group (on top of its children).
    Into(NodeId),
}

pub fn setup_style(ctx: &egui::Context) {
    theme::apply(ctx);
}

pub(crate) fn c32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}
pub(crate) fn from32(c: Color32) -> Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color::rgba(r, g, b, a)
}

/// Section header, as in a macOS sidebar or inspector: 11pt semibold, secondary colour.
pub(crate) fn section(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::semibold(theme::CONTROL_LABEL))
            .color(theme::pal(ui).text),
    );
}

pub(crate) fn title_text(text: impl Into<String>) -> RichText {
    RichText::new(text).font(theme::semibold(theme::BODY))
}

/// Return whether to save the edit once the text field closes.
pub(crate) fn finish_rename(ui: &Ui, response: &egui::Response, escape: bool) -> Option<bool> {
    let id = response.id.with("rename-focus");
    let frame = ui.ctx().cumulative_frame_nr();
    let previous = ui.data_mut(|data| {
        let previous = data.get_temp::<u64>(id);
        data.insert_temp(id, frame);
        previous
    });
    if !escape && previous.is_none_or(|last| frame.saturating_sub(last) > 1) {
        response.request_focus();
        return None;
    }
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if escape || response.lost_focus() || (response.has_focus() && enter) {
        ui.data_mut(|data| data.remove::<u64>(id));
        response.surrender_focus();
        Some(!escape)
    } else {
        None
    }
}

/// Lay out the chrome and return the remaining canvas rectangle (logical px).
pub fn draw(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) -> egui::Rect {
    let playing = st.player.is_some();
    if !playing {
        workspace::window_bar(ui, ed, st);
    }
    if let Some(hv) = &mut st.home {
        home::draw(
            ui,
            hv,
            st.translucent_sidebar,
            &mut st.options,
            &mut st.options_dirty,
        );
        return egui::Rect::NOTHING;
    }
    sync_layer_page(ed, st);
    if st
        .renaming
        .as_ref()
        .is_some_and(|(id, _)| ed.doc.get(*id).is_none())
    {
        st.renaming = None;
    }
    for ev in std::mem::take(&mut ed.ui_events) {
        use crate::editor::commands::UiEvent;
        match ev {
            UiEvent::TogglePalette => st.palette.toggle(),
            UiEvent::Rename(id) => {
                if let Some(n) = ed.doc.get(id) {
                    st.renaming = Some((id, n.name.clone()));
                    st.workspace.show_layers();
                }
            }
            UiEvent::ToggleUi => st.workspace.collapsed = !st.workspace.collapsed,
            UiEvent::ToggleHelp => st.show_help = !st.show_help,
            UiEvent::ToggleGrid => st.show_grid_off = !st.show_grid_off,
            UiEvent::ToggleComments => {
                st.comments.hidden = !st.comments.hidden;
                ed.status = if st.comments.hidden {
                    "Comments hidden. Shift+C shows them again".into()
                } else {
                    "Comments shown".into()
                };
            }
            UiEvent::Comment { node, world } => st.comments.start(ed, node, world),
            UiEvent::GeneratePrompt(id) => st.workspace.ask_prompt(id),
        }
    }
    if st.preview {
        let canvas = ui.available_rect_before_wrap();
        workspace::preview_controls(ui.ctx(), canvas, ed, st);
        if st.preview {
            if let Some(player) = &mut st.player {
                player.interact(ui, canvas, st.reduced_motion);
            }
            return canvas;
        }
        if playing {
            workspace::window_bar(ui, ed, st);
        }
    }
    let canvas = workspace::panels(ui, ed, st);
    workspace::floating(ui.ctx(), ed, st, canvas);
    workspace::generate_prompt(ui.ctx(), ed, st, canvas);
    comments::canvas(ui.ctx(), ed, &mut st.comments, canvas);
    workspace::toolbar(ui.ctx(), ed, st, canvas);
    status(ui.ctx(), ed, canvas);
    palette::draw(ui.ctx(), ed, st, canvas);
    if st.show_help {
        help(ui.ctx(), st, canvas);
    }
    canvas
}

fn menu_item(ui: &mut Ui, ed: &mut Editor, label: &str, action: Action) {
    if ui
        .add(egui::Button::new(label).shortcut_text(shortcuts::chord_text(action)))
        .clicked()
    {
        ed.run(action);
        ui.close();
    }
}

fn menu_entries(ui: &mut Ui, ed: &mut Editor, entries: &[shortcuts::MenuEntry]) {
    for e in entries {
        match e {
            shortcuts::MenuEntry::Item(label, a) => menu_item(ui, ed, label, *a),
            shortcuts::MenuEntry::Separator => {
                ui.separator();
            }
            shortcuts::MenuEntry::Submenu(label, items) => {
                ui.menu_button(*label, |ui| menu_entries(ui, ed, items));
            }
        }
    }
}

/// egui menus for platforms without a native menu bar (inline, so the toolbar row keeps
/// the title and zoom controls).
fn menu_bar(ui: &mut Ui, ed: &mut Editor) {
    for (title, entries) in shortcuts::menus() {
        ui.menu_button(title, |ui| {
            menu_entries(ui, ed, &entries);
        });
    }
}

fn sync_layer_page(ed: &Editor, st: &mut UiState) {
    let page = ed.active_page_id();
    if st.workspace.page_id != page {
        st.workspace.page_id = page.to_owned();
        st.renaming = None;
        st.layer_drag = None;
    }
}

fn layers(ui: &mut Ui, ed: &mut Editor, st: &mut UiState, compact: bool) {
    let query = st.workspace.search.trim().to_lowercase();
    pages::panel(ui, ed, st, compact, &query);
    sync_layer_page(ed, st);
    ui.add_space(theme::SECTION_GAP);
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(
        r.x_range(),
        r.top(),
        egui::Stroke::new(1.0, theme::pal(ui).separator),
    );
    ui.add_space(theme::SECTION_GAP);
    let p = theme::pal(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = if compact { 4.0 } else { 8.0 };
        ui.label(
            RichText::new("Layers")
                .font(theme::semibold(theme::CONTROL_LABEL))
                .color(p.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let some = !ed.selection.is_empty();
            ui.add_enabled_ui(some, |ui| {
                if theme::icon_button(ui, Icon::ChevronDown, 16.0, false)
                    .on_hover_text("Send backward")
                    .clicked()
                {
                    ed.run(Action::Backward);
                }
                if theme::icon_button(ui, Icon::ChevronUp, 16.0, false)
                    .on_hover_text("Bring forward")
                    .clicked()
                {
                    ed.run(Action::Forward);
                }
            });
        });
    });
    ui.add_space(2.0);
    let filter = (!query.is_empty()).then(|| {
        let mut visible = HashSet::new();
        for node in ed
            .doc
            .nodes
            .values()
            .filter(|n| n.name.to_lowercase().contains(&query))
        {
            let mut id = Some(node.id);
            while let Some(current) = id.filter(|id| visible.insert(*id)) {
                id = ed.doc.get(current).and_then(|n| n.parent);
            }
        }
        visible
    });
    egui::ScrollArea::vertical()
        .id_salt("layers-scroll")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::ROW_GAP;
            let roots = ed.doc.root.clone();
            if filter.as_ref().is_some_and(HashSet::is_empty) {
                ui.label(RichText::new("No matching layers").small().weak());
            } else if roots.is_empty() {
                ui.label(
                    RichText::new("Nothing here yet. Pick a tool below\nand draw on the canvas.")
                        .size(theme::SECONDARY)
                        .color(theme::pal(ui).secondary),
                );
            }
            st.layer_rows.clear();
            for id in roots.iter().rev() {
                layer_row(ui, ed, st, *id, 0, filter.as_ref());
            }
            if filter.is_none() {
                layer_drag(ui, ed, st);
            }
        });
}

/// Drag-and-drop reordering in the layers tree: above / below a row, or into a frame/group.
fn layer_drag(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    let Some((dragged, _)) = st.layer_drag else {
        return;
    };
    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let target = st
        .layer_rows
        .iter()
        .find(|(_, r, _)| r.y_range().expand(theme::ROW_GAP / 2.0).contains(pos.y))
        .copied();
    let drop = target.and_then(|(id, r, _)| {
        if id == dragged || ed.doc.is_ancestor(dragged, id) {
            return None;
        }
        let n = ed.doc.get(id)?;
        let t = (pos.y - r.top()) / r.height();
        Some(if n.is_container() && (0.3..0.7).contains(&t) {
            LayerDrop::Into(id)
        } else if t < 0.5 {
            LayerDrop::Above(id)
        } else {
            LayerDrop::Below(id)
        })
    });
    st.layer_drag = Some((dragged, drop));
    // Indicator.
    if let (Some(d), Some((_, r, depth))) = (drop, target) {
        let x0 = layer_glyph_left(r, depth);
        let stroke = egui::Stroke::new(2.0, theme::accent());
        match d {
            LayerDrop::Above(_) => {
                ui.painter().hline(x0..=r.right(), r.top(), stroke);
            }
            LayerDrop::Below(_) => {
                ui.painter().hline(x0..=r.right(), r.bottom(), stroke);
            }
            LayerDrop::Into(_) => {
                ui.painter()
                    .rect_stroke(r, theme::ROW_RADIUS, stroke, egui::StrokeKind::Inside);
            }
        }
    }
    if ui.input(|i| i.pointer.any_released()) {
        st.layer_drag = None;
        if let Some(d) = drop {
            drop_layer(ed, dragged, d);
        }
    }
}

/// Move a layer in the tree (keeping its position on the canvas).
pub fn drop_layer(ed: &mut Editor, id: NodeId, d: LayerDrop) {
    let (parent, index) = match d {
        LayerDrop::Into(c) => (Some(c), None),
        LayerDrop::Above(t) | LayerDrop::Below(t) => {
            let parent = ed.doc.get(t).and_then(|n| n.parent);
            let list: Vec<NodeId> = ed
                .doc
                .children(parent)
                .iter()
                .copied()
                .filter(|x| *x != id)
                .collect();
            let i = list.iter().position(|x| *x == t).unwrap_or(0);
            (
                parent,
                Some(if matches!(d, LayerDrop::Above(_)) {
                    i + 1
                } else {
                    i
                }),
            )
        }
    };
    if parent.is_some_and(|p| p == id || ed.doc.is_ancestor(id, p)) {
        return;
    }
    ed.edit("Move layer", |tx| {
        let same = tx.doc().get(id).and_then(|n| n.parent) == parent;
        if same {
            if let Some(i) = index {
                tx.move_to_index(id, i);
            } else {
                let len = tx.doc().children(parent).len();
                tx.move_to_index(id, len);
            }
        } else {
            tx.reparent(id, parent, index);
        }
    });
    ed.selection = vec![id];
}

/// The most shapes a layer glyph traces before it falls back to the type icon.
const GLYPH_SHAPES: usize = 48;

/// Vector layers draw their own outline as the layer glyph, as Figma does: a pen path, or an
/// imported SVG (a frame that doesn't clip, without auto layout, holding only vector shapes
/// and at least one path). Returns the shapes to trace, or None to use the type icon.
fn vector_glyph_shapes(ed: &Editor, n: &crate::model::Node) -> Option<Vec<NodeId>> {
    match &n.kind {
        NodeKind::Path { .. } => return Some(vec![n.id]),
        NodeKind::Frame { clip: false } if n.layout.is_none() && !n.children.is_empty() => {}
        _ => return None,
    }
    let mut shapes = Vec::new();
    let mut stack = n.children.clone();
    let mut path = false;
    while let Some(id) = stack.pop() {
        let c = ed.doc.get(id)?;
        match &c.kind {
            NodeKind::Group => stack.extend(c.children.iter().copied()),
            NodeKind::Frame { .. } if c.layout.is_none() => {
                stack.extend(c.children.iter().copied())
            }
            NodeKind::Path { .. } => {
                path = true;
                shapes.push(id);
            }
            NodeKind::Rect
            | NodeKind::Ellipse
            | NodeKind::Polygon { .. }
            | NodeKind::Star { .. }
            | NodeKind::Line { .. }
            | NodeKind::Stroke { .. } => shapes.push(id),
            _ => return None,
        }
        if shapes.len() + stack.len() > GLYPH_SHAPES {
            return None;
        }
    }
    path.then_some(shapes)
}

/// Trace a vector layer's outline into the glyph square. Returns false when the layer isn't a
/// vector graphic, or its outline can't be drawn, so the caller paints the type icon.
fn paint_vector_glyph(
    painter: &egui::Painter,
    glyph: egui::Rect,
    ed: &Editor,
    n: &crate::model::Node,
    color: Color32,
) -> bool {
    let Some(ids) = vector_glyph_shapes(ed, n) else {
        return false;
    };
    let shapes: Vec<_> = ids
        .iter()
        .filter_map(|id| {
            let node = ed.doc.get(*id)?;
            let wr = ed.doc.world_rect(*id)?;
            Some((crate::render::draw::shape_path(node, wr)?, wr))
        })
        .collect();
    let Some(bounds) =
        crate::geom::Rect::union_all(&shapes.iter().map(|s| s.1).collect::<Vec<_>>())
    else {
        return false;
    };
    let span = bounds.w.max(bounds.h);
    if span <= 0.0 {
        return false;
    }
    // Leave room for the stroke so the outline isn't clipped at the glyph's edge.
    let scale = f64::from(glyph.width() - 2.0) / span;
    let center = bounds.center();
    let at = |p: crate::geom::V2| {
        glyph.center()
            + egui::vec2(
                ((p.x - center.x) * scale) as f32,
                ((p.y - center.y) * scale) as f32,
            )
    };
    let stroke = egui::Stroke::new(1.25, color);
    for (path, _) in &shapes {
        for poly in path.flatten(0.35 / scale) {
            let pts: Vec<_> = poly.pts.iter().map(|p| at(*p)).collect();
            painter.add(if poly.closed {
                egui::Shape::closed_line(pts, stroke)
            } else {
                egui::Shape::line(pts, stroke)
            });
        }
    }
    true
}

fn node_icon(ed: &Editor, n: &crate::model::Node) -> Icon {
    use crate::model::{Direction, Head, Paint};

    if n.component {
        return Icon::Component;
    }
    if ed.is_instance_root(n.id) {
        return Icon::Instance;
    }
    let image = || {
        n.style
            .fills
            .iter()
            .any(|paint| matches!(paint, Paint::Image { .. }))
    };

    match &n.kind {
        NodeKind::Frame { .. } if n.children.is_empty() && image() => Icon::Image,
        NodeKind::Frame { clip: false }
            if n.children.is_empty()
                && n.layout.is_some()
                && (!n.style.fills.is_empty() || n.style.stroke.is_some()) =>
        {
            // HTML imports represent decorative boxes as frames. Identify their visible
            // shape without changing the editable node or its layout settings.
            let (w, h) = (n.rect.w, n.rect.h);
            if h <= 2.0 && w >= 4.0 * h {
                Icon::Divider
            } else if w <= 2.0 && h >= 4.0 * w {
                Icon::Line
            } else if w.min(h) > 0.0
                && (w - h).abs() <= w.min(h) * 0.1
                && n.style
                    .corner_radii()
                    .iter()
                    .all(|radius| *radius >= w.min(h) * 0.48)
            {
                Icon::Ellipse
            } else {
                Icon::Rect
            }
        }
        NodeKind::Frame { clip } if !n.children.is_empty() && (!clip || n.parent.is_some()) => {
            match &n.layout {
                Some(layout) if layout.direction == Direction::Horizontal => Icon::LayoutRow,
                Some(_) => Icon::LayoutColumn,
                None if !clip => Icon::Section,
                None => Icon::Frame,
            }
        }
        NodeKind::Frame { .. } => Icon::Frame,
        NodeKind::Group => Icon::Group,
        NodeKind::Connector {
            start,
            end,
            start_head,
            end_head,
            ..
        } if start.is_some()
            || end.is_some()
            || (*start_head == Head::None && *end_head == Head::None) =>
        {
            Icon::Connector
        }
        NodeKind::Connector { .. } => Icon::Arrow,
        NodeKind::Sticky { .. } => Icon::Sticky,
        NodeKind::Path { .. } => Icon::VectorPath,
        NodeKind::Polygon { sides: 4 } => Icon::Diamond,
        NodeKind::Polygon { .. } => Icon::Polygon,
        NodeKind::Star { .. } => Icon::Star,
        NodeKind::Rect if image() => Icon::Image,
        NodeKind::Rect => Icon::Rect,
        NodeKind::Ellipse => Icon::Ellipse,
        NodeKind::Line { .. } => Icon::Line,
        NodeKind::Text { .. } => Icon::Text,
        NodeKind::Stroke { .. } => Icon::Ink,
    }
}

fn layer_glyph_left(row: egui::Rect, depth: usize) -> f32 {
    let left = row.left() + theme::ROW_INSET + depth as f32 * theme::TREE_INDENT;
    (left + theme::DISCLOSURE_SLOT).min(row.right() - 60.0)
}

/// One sidebar row with a disclosure chevron, layer type, name, and visibility controls.
fn layer_row(
    ui: &mut Ui,
    ed: &mut Editor,
    st: &mut UiState,
    id: NodeId,
    depth: usize,
    filter: Option<&HashSet<NodeId>>,
) {
    if filter.is_some_and(|ids| !ids.contains(&id)) {
        return;
    }
    let Some(n) = ed.doc.get(id).cloned() else {
        return;
    };
    let p = theme::pal(ui);
    let selected = ed.selection.contains(&id);
    let width = ui.available_width();
    let height = if depth == 0 {
        theme::CONTROL_HEIGHT
    } else {
        theme::COMPACT_ROW_HEIGHT
    };
    let (row, resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
    st.layer_rows.push((id, row, depth));
    if resp.drag_started() && !n.locked && filter.is_none() {
        st.layer_drag = Some((id, None));
    }
    let hovered = ui.rect_contains_pointer(row);
    if selected {
        ui.painter().rect_filled(row, theme::ROW_RADIUS, p.selected);
    } else if hovered {
        ui.painter().rect_filled(row, theme::ROW_RADIUS, p.hover);
    }
    let fg = if n.visible { p.text } else { p.secondary };
    let fg2 = if selected { p.icon } else { p.icon_muted };
    let glyph_left = layer_glyph_left(row, depth);
    let cy = row.center().y;
    let sq = |x: f32, s: f32| {
        egui::Rect::from_center_size(egui::pos2(x + s / 2.0, cy), egui::vec2(s, s))
    };

    // Disclosure chevron.
    if !n.children.is_empty() && filter.is_none() {
        let open = !st.collapsed.contains(&id);
        let r = sq(glyph_left - theme::DISCLOSURE_SLOT, theme::DISCLOSURE_SLOT);
        let cr = ui.interact(
            r.expand(2.0),
            ui.id().with(("disclose", id)),
            egui::Sense::click(),
        );
        theme::paint_icon(
            ui.painter(),
            r.shrink(2.0),
            if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            fg2,
        );
        if cr.clicked() {
            if open {
                st.collapsed.insert(id);
            } else {
                st.collapsed.remove(&id);
            }
        }
    }
    let glyph = sq(glyph_left, theme::ROW_GLYPH).shrink(1.5);
    if !paint_vector_glyph(ui.painter(), glyph, ed, &n, fg2) {
        theme::paint_icon(ui.painter(), glyph, node_icon(ed, &n), fg2);
    }
    let x = glyph_left + theme::ROW_GLYPH + theme::ICON_GAP;

    // Trailing eye / lock buttons: always shown when hidden or locked, otherwise on hover.
    let mut right = row.right() - theme::ROW_INSET;
    let mut trailing = |ui: &mut Ui, icon: Icon, tip: &str, show: bool| -> bool {
        let r = egui::Rect::from_center_size(egui::pos2(right - 9.0, cy), egui::vec2(18.0, 18.0));
        if !show {
            return false;
        }
        right -= 20.0;
        let b = ui.interact(r, ui.id().with((tip, id)), egui::Sense::click());
        if b.hovered() {
            ui.painter().rect_filled(
                r,
                theme::CONTROL_RADIUS,
                if selected {
                    Color32::from_white_alpha(40)
                } else {
                    p.hover
                },
            );
        }
        theme::paint_icon(ui.painter(), r.shrink(3.0), icon, fg2);
        b.on_hover_text(tip).clicked()
    };
    let eye = if n.visible { Icon::Eye } else { Icon::EyeSlash };
    if trailing(
        ui,
        eye,
        if n.visible { "Hide" } else { "Show" },
        hovered || !n.visible,
    ) {
        ed.edit(if n.visible { "Hide" } else { "Show" }, |tx| {
            tx.node_mut(id).unwrap().visible = !n.visible
        });
    }
    let lock = if n.locked { Icon::Lock } else { Icon::LockOpen };
    if trailing(
        ui,
        lock,
        if n.locked { "Unlock" } else { "Lock" },
        hovered || n.locked,
    ) {
        ed.edit(if n.locked { "Unlock" } else { "Lock" }, |tx| {
            tx.node_mut(id).unwrap().locked = !n.locked
        });
    }

    // Name, or an inline rename field.
    let name_rect = egui::Rect::from_min_max(
        egui::pos2(x, row.top()),
        egui::pos2(right.max(x), row.bottom()),
    );
    let editing = st
        .renaming
        .as_ref()
        .is_some_and(|(target, _)| *target == id);
    if let Some((rid, name)) = &mut st.renaming
        && *rid == id
    {
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let response = ui.put(
            name_rect.shrink2(egui::vec2(0.0, 2.0)),
            egui::TextEdit::singleline(name).id(ui.id().with(("rename-layer", id))),
        );
        if let Some(confirmed) = finish_rename(ui, &response, escape) {
            let (_, name) = st.renaming.take().unwrap();
            let name = name.trim();
            if confirmed && !name.is_empty() && name != n.name {
                ed.edit("Rename", |tx| {
                    if let Some(node) = tx.node_mut(id) {
                        node.name = name.to_owned();
                    }
                });
            }
        }
    } else {
        let font = if selected || (depth == 0 && n.is_container()) {
            theme::semibold(theme::BODY)
        } else {
            egui::FontId::proportional(theme::BODY)
        };
        let mut job = egui::text::LayoutJob::simple_singleline(n.name.clone(), font, fg);
        job.wrap.max_width = name_rect.width().max(0.0);
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        let clip = ui
            .painter()
            .with_clip_rect(name_rect.intersect(ui.clip_rect()));
        clip.galley(egui::pos2(x, cy - galley.size().y / 2.0), galley, fg);
    }

    if !editing {
        resp.context_menu(|ui| {
            if ui.button("Rename").clicked() {
                st.renaming = Some((id, n.name.clone()));
                ui.close();
            }
            if ui
                .add_enabled(
                    !ed.doc.is_effectively_locked(id),
                    egui::Button::new("Delete"),
                )
                .clicked()
            {
                if !selected {
                    ed.select(vec![id]);
                }
                ed.run(Action::Delete);
                ui.close();
            }
        });
    }
    if !editing && resp.double_clicked() {
        st.renaming = Some((id, n.name.clone()));
    } else if !editing && resp.clicked() {
        ed.end_text_edit();
        if ui.input(|i| i.modifiers.shift || i.modifiers.command) {
            if selected {
                ed.selection.retain(|s| *s != id);
            } else {
                ed.selection.push(id);
            }
        } else {
            ed.selection = vec![id];
        }
    }
    if hovered {
        ed.hover = Some(id);
    }
    if filter.is_some() || !st.collapsed.contains(&id) {
        for c in n.children.iter().rev() {
            layer_row(ui, ed, st, *c, depth + 1, filter);
        }
    }
}

fn tool_icon(t: Tool) -> Icon {
    match t {
        Tool::Select => Icon::Pointer,
        Tool::Hand => Icon::Hand,
        Tool::Frame => Icon::Frame,
        Tool::Rect => Icon::Rect,
        Tool::Ellipse => Icon::Ellipse,
        Tool::Polygon => Icon::Polygon,
        Tool::Diamond => Icon::Diamond,
        Tool::Arrow => Icon::Arrow,
        Tool::Sticky => Icon::Sticky,
        Tool::Laser => Icon::Laser,
        Tool::Star => Icon::Star,
        Tool::Pen => Icon::Pen,
        Tool::Line => Icon::Line,
        Tool::Text => Icon::Text,
        Tool::Pencil => Icon::Pencil,
        Tool::Eraser => Icon::Eraser,
        Tool::Comment => Icon::Comment,
        Tool::Generate => Icon::ImageAi,
    }
}

fn status(ctx: &egui::Context, ed: &Editor, canvas: egui::Rect) {
    if ed.status.is_empty() {
        return;
    }
    egui::Area::new("status".into())
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(egui::pos2(canvas.left() + 12.0, canvas.bottom() - 12.0))
        .interactable(false)
        .show(ctx, |ui| {
            // One line: an Area sizes to its last width, so a long path would otherwise
            // wrap a word per line.
            ui.add(egui::Label::new(RichText::new(&ed.status).weak().small()).extend());
        });
}

fn help(ctx: &egui::Context, st: &mut UiState, canvas: egui::Rect) {
    let width = 820.0f32.min(canvas.width() - 40.0);
    egui::Area::new("help".into())
        .order(egui::Order::Foreground)
        .fade_in(false)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(canvas.center())
        .show(ctx, |ui| {
            let p = theme::pal(ui);
            egui::Frame::popup(ui.style())
                .fill(p.popover)
                .corner_radius(theme::PANEL_RADIUS)
                .inner_margin(16.0)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Keyboard shortcuts").font(theme::semibold(15.0)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Done").on_hover_text("Close (Esc)").clicked() {
                                st.show_help = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    let sections = shortcuts::help_sections();
                    egui::ScrollArea::vertical()
                        .max_height((canvas.height() - 160.0).max(200.0))
                        .show(ui, |ui| {
                            ui.columns(3, |cols| {
                                // Balance columns by row count.
                                let total: usize = sections.iter().map(|(_, r)| r.len() + 2).sum();
                                let mut acc = 0;
                                for (i, (title, rows)) in sections.iter().enumerate() {
                                    let col = (acc * 3 / total.max(1)).min(2);
                                    acc += rows.len() + 2;
                                    let ui = &mut cols[col];
                                    ui.label(title_text(*title));
                                    egui::Grid::new(("keys", i)).num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
                                        for (k, d) in rows {
                                            ui.label(
                                                RichText::new(k)
                                                    .font(theme::medium(11.5))
                                                    .color(p.secondary),
                                            );
                                            ui.label(RichText::new(*d).size(12.0));
                                            ui.end_row();
                                        }
                                    });
                                    ui.add_space(10.0);
                                }
                            });
                        });
                    ui.label(
                        RichText::new("Space-drag pans · wheel pans · ⌘/Ctrl+wheel or pinch zooms · ⌥-drag duplicates · hold ⌥ to measure")
                            .size(theme::SECONDARY)
                            .color(p.secondary),
                    );
                });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.show_help = false;
    }
}

fn theme_button(ui: &mut Ui, options: &mut crate::options::Options, dirty: &mut bool) {
    use crate::options::ThemeChoice;
    let dark = ui.visuals().dark_mode;
    let icon = if dark { Icon::Sun } else { Icon::Moon };
    let label = if dark {
        "Use light theme"
    } else {
        "Use dark theme"
    };
    if theme::icon_button(ui, icon, 24.0, false)
        .on_hover_text(label)
        .clicked()
    {
        options.theme = if dark {
            ThemeChoice::Light
        } else {
            ThemeChoice::Dark
        };
        theme::set_preference(ui.ctx(), options.theme);
        *dirty = true;
    }
}

#[cfg(test)]
mod layer_icon_tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::{AutoLayout, Direction, Node, Paint};

    #[test]
    fn uses_visible_shapes_for_imported_leaves_and_layout_for_containers() {
        let ed = Editor::default();
        let mut layer = Node::new(
            NodeId(1),
            NodeKind::Frame { clip: false },
            Rect::new(0.0, 0.0, 24.0, 24.0),
        );
        layer.name = "Frame".into();
        layer.layout = Some(AutoLayout::default());
        layer.style.fills = vec![Paint::solid(Color::WHITE)];
        assert_eq!(node_icon(&ed, &layer), Icon::Rect);

        layer.style.corner_radius = 12.0;
        assert_eq!(node_icon(&ed, &layer), Icon::Ellipse);
        layer.rect.h = 1.0;
        assert_eq!(node_icon(&ed, &layer), Icon::Divider);

        layer.children.push(NodeId(2));
        assert_eq!(node_icon(&ed, &layer), Icon::LayoutRow);
        layer.layout.as_mut().unwrap().direction = Direction::Vertical;
        assert_eq!(node_icon(&ed, &layer), Icon::LayoutColumn);
        layer.kind = NodeKind::Frame { clip: true };
        assert_eq!(node_icon(&ed, &layer), Icon::Frame);

        layer.children.clear();
        layer.kind = NodeKind::Polygon { sides: 4 };
        assert_eq!(node_icon(&ed, &layer), Icon::Diamond);
        layer.kind = NodeKind::Path {
            subpaths: Vec::new(),
            fill_rule: Default::default(),
        };
        assert_eq!(node_icon(&ed, &layer), Icon::VectorPath);
    }

    #[test]
    fn imported_svgs_and_paths_trace_their_shape_but_sections_keep_the_icon() {
        use crate::model::{PathPoint, SubPath};
        let mut ed = Editor::default();
        let path = || NodeKind::Path {
            subpaths: vec![SubPath {
                points: [(0.0, 0.0), (10.0, 0.0), (5.0, 8.0)]
                    .map(|(x, y)| PathPoint::corner(crate::geom::v2(x, y)))
                    .to_vec(),
                closed: true,
            }],
            fill_rule: Default::default(),
        };
        let r = Rect::new(0.0, 0.0, 24.0, 24.0);
        ed.begin("Build");
        let (svg, section, auto) = {
            let mut tx = ed.tx();
            let mut add = |kind: NodeKind, parent: Option<NodeId>, layout: bool| {
                let id = tx.alloc_id();
                let mut n = Node::new(id, kind, r);
                n.layout = layout.then(AutoLayout::default);
                tx.insert(n, parent, None)
            };
            let svg = add(NodeKind::Frame { clip: false }, None, false);
            add(path(), Some(svg), false);
            add(NodeKind::Ellipse, Some(svg), false);
            // A section of plain boxes has no path, so it isn't an imported graphic.
            let section = add(NodeKind::Frame { clip: false }, None, false);
            add(NodeKind::Rect, Some(section), false);
            add(NodeKind::Ellipse, Some(section), false);
            let auto = add(NodeKind::Frame { clip: false }, None, true);
            add(path(), Some(auto), false);
            (svg, section, auto)
        };
        ed.commit();
        let shapes = |id| vector_glyph_shapes(&ed, ed.doc.get(id).unwrap());

        // An imported SVG traces both of its shapes.
        assert_eq!(shapes(svg).map(|s| s.len()), Some(2));
        // A pen path traces itself.
        let p = ed.doc.get(svg).unwrap().children[0];
        assert_eq!(shapes(p), Some(vec![p]));
        // A section of plain boxes, or an auto layout frame, keeps its type icon.
        assert_eq!(shapes(section), None);
        assert_eq!(shapes(auto), None);
        assert_eq!(node_icon(&ed, ed.doc.get(section).unwrap()), Icon::Section);
    }
}
