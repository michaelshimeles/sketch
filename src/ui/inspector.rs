//! The Design inspector: macOS-style grouped sections for the selection's geometry, layout,
//! constraints, text, fills, stroke and layer properties. Edits are coalesced per field so a
//! drag on a number is one undo step, and edits inside instances become overrides.

use super::{UiState, c32, from32, title_text};
use crate::editor::vector_ops::BoolOp;
use crate::editor::{AppRequest, Editor};
use crate::geom::v2;
use crate::model::{
    Align, AutoLayout, BlendMode, Cap, Color, Constraint, Direction, ImageMode, Join, LineStyle,
    Node, NodeId, NodeKind, Outline, Paint, Shadow, Sizing, Stop, StrokeAlign, TextAlign,
};
use crate::theme;
use egui::{RichText, Ui};

mod effects;
mod filters;
mod guides;
mod other_styles;
mod picker;
pub mod reorder;
mod tokens;

const LABEL_W: f32 = 64.0;
const FIELD_PADDING: egui::Margin = egui::Margin::symmetric(6, 3);

/// Apply a property edit as a coalesced transaction keyed by field + selection.
pub fn apply(ed: &mut Editor, field: &str, ids: &[NodeId], f: impl Fn(&mut Node)) {
    let key = format!("{field}:{ids:?}");
    ed.begin_coalescing(&format!("Change {field}"), Some(&key));
    {
        let mut tx = ed.tx();
        for id in ids {
            if let Some(n) = tx.node_mut(*id) {
                f(n);
            }
        }
    }
    ed.mark_overrides(ids, field);
    for id in ids {
        ed.fit_text(*id);
    }
    ed.commit();
}

/// [`apply`], also dropping the design token links on `props` (camelCase CSS): a value set
/// by hand replaces the token's.
pub fn apply_unlinking(
    ed: &mut Editor,
    field: &str,
    ids: &[NodeId],
    props: &[&str],
    f: impl Fn(&mut Node),
) {
    apply(ed, field, ids, |n| {
        f(n);
        for p in props {
            crate::tokens::unlink(&mut n.tokens, p);
        }
    });
}

/// True when `f` gives different values across the selection, so the field shows "Mixed".
pub(super) fn mixed<T: PartialEq>(ed: &Editor, ids: &[NodeId], f: impl Fn(&Node) -> T) -> bool {
    let mut it = ids.iter().filter_map(|id| ed.doc.get(*id)).map(f);
    let Some(first) = it.next() else {
        return false;
    };
    it.any(|v| v != first)
}

/// The "Click to replace mixed …" row of a section whose lists differ across the selection.
/// Returns true when it is clicked.
fn replace_mixed(ui: &mut Ui, noun: &str) -> bool {
    let w = ui.available_width();
    ui.add(
        egui::Button::new(
            RichText::new(format!("Click to replace mixed {noun}"))
                .size(theme::SECONDARY + 1.0)
                .color(theme::pal(ui).secondary),
        )
        .min_size(egui::vec2(w, FIELD_H)),
    )
    .on_hover_text("Copy the first layer's list to every selected layer")
    .clicked()
}

fn seal_on_release(ed: &mut Editor, r: &egui::Response) {
    if r.drag_stopped() || r.lost_focus() {
        ed.history.seal();
    }
}

/// A row: secondary label on the left, controls on the right.
pub(super) fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let (r, _) = ui.allocate_exact_size(egui::vec2(LABEL_W, FIELD_H), egui::Sense::hover());
        ui.painter().text(
            r.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(theme::SECONDARY + 1.0),
            theme::pal(ui).secondary,
        );
        add(ui)
    })
    .inner
}

/// Field height, shared by number fields, dropdowns and buttons in the panel.
const FIELD_H: f32 = theme::COMPACT_ROW_HEIGHT;
/// Space between the columns of a row.
const GAP: f32 = 8.0;
/// The token button that follows a field that can link a design token.
const TOKEN_W: f32 = 18.0 + GAP;

/// The width of one column when the remaining row splits into `n` equal columns.
pub(super) fn cols(ui: &Ui, n: usize) -> f32 {
    let n = n.max(1) as f32;
    ((ui.available_width() - GAP * (n - 1.0)) / n).floor()
}

/// A row laid out on the panel's column grid.
pub(super) fn grid_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        add(ui)
    })
    .inner
}

/// A section title with optional actions (add, remove) on the right, as in Figma and Paper.
pub(super) fn section_header(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    section_header_add(ui, title, false, actions);
}

/// [`section_header`] for a section that can start empty. When `empty`, clicking the title
/// row (anywhere the buttons are not) returns true, and the caller adds the first row, as
/// the "+" does. The row shows a pointer cursor then.
pub(super) fn section_header_add(
    ui: &mut Ui,
    title: &str,
    empty: bool,
    actions: impl FnOnce(&mut Ui),
) -> bool {
    let rect = egui::Rect::from_min_size(
        ui.available_rect_before_wrap().min,
        egui::vec2(ui.available_width(), FIELD_H),
    );
    // Registered before the buttons, so they stay on top and keep their own clicks.
    let resp = ui.interact(
        rect,
        ui.id().with(("section-title", title)),
        if empty {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    ui.horizontal(|ui| {
        ui.set_min_height(FIELD_H);
        ui.label(title_text(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
    });
    empty
        && resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

/// A number field with its label inside on the left, like Figma's "X 120". Dragging the
/// label scrubs the value; clicking the value types a new one.
pub(super) fn num_field(
    ui: &mut Ui,
    ed: &mut Editor,
    prefix: &str,
    value: f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
) -> Option<f64> {
    num_input(ui, ed, prefix, "", value, speed, range, width)
}

/// [`num_field`] with a [`NumMode`].
#[allow(clippy::too_many_arguments)]
pub(super) fn num_field_with(
    ui: &mut Ui,
    ed: &mut Editor,
    prefix: &str,
    mode: NumMode,
    value: f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
) -> Option<f64> {
    num_input_with(ui, ed, prefix, "", mode, value, speed, range, width)
}

/// How a number field differs from the plain one.
#[derive(Clone, Copy, Default)]
pub(super) struct NumMode {
    /// The selection holds different values: show an empty field with a "Mixed" hint.
    pub mixed: bool,
    /// 0 reads "Auto", and typing "auto" sets 0 (line height).
    pub auto_zero: bool,
}

/// The text of a number as the field shows it: at most two decimals, "Auto" for 0 when asked.
pub(super) fn num_text(n: f64, auto_zero: bool) -> String {
    if auto_zero && n == 0.0 {
        return "Auto".into();
    }
    let t = format!("{n:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A number typed into a field: a trailing unit is ignored, and "auto" means 0 when asked.
pub(super) fn parse_num(s: &str, suffix: &str, auto_zero: bool) -> Option<f64> {
    let t = s.trim();
    if auto_zero && t.eq_ignore_ascii_case("auto") {
        return Some(0.0);
    }
    let t = t.strip_suffix(suffix.trim()).unwrap_or(t).trim();
    t.replace(',', ".").parse().ok()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn num_input(
    ui: &mut Ui,
    ed: &mut Editor,
    prefix: &str,
    suffix: &str,
    value: f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
) -> Option<f64> {
    num_input_with(
        ui,
        ed,
        prefix,
        suffix,
        NumMode::default(),
        value,
        speed,
        range,
        width,
    )
}

/// [`num_input`] with a [`NumMode`].
#[allow(clippy::too_many_arguments)]
pub(super) fn num_input_with(
    ui: &mut Ui,
    ed: &mut Editor,
    prefix: &str,
    suffix: &str,
    mode: NumMode,
    value: f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    width: f32,
) -> Option<f64> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, FIELD_H), egui::Sense::hover());
    let p = theme::pal(ui);
    let enabled = ui.is_enabled();
    let hovered = enabled && ui.rect_contains_pointer(rect);
    let fill = if hovered {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        p.control
    };
    ui.painter().rect(
        rect,
        theme::CONTROL_RADIUS,
        fill,
        egui::Stroke::new(1.0, p.control_border),
        egui::StrokeKind::Inside,
    );
    let mut v = value;
    let label = prefix.trim();
    let mut value_rect = rect.shrink2(egui::vec2(8.0, 0.0));
    let mut scrubbed = None;
    if !label.is_empty() {
        let font = egui::FontId::proportional(theme::SECONDARY + 1.0);
        let galley = ui.painter().layout_no_wrap(
            label.to_string(),
            font,
            if enabled { p.secondary } else { p.tertiary },
        );
        let lw = (galley.size().x + 14.0).max(22.0).min(width * 0.6);
        let lrect = egui::Rect::from_min_size(rect.min, egui::vec2(lw, FIELD_H));
        ui.painter()
            .galley(lrect.center() - galley.size() * 0.5, galley, p.secondary);
        let id = ui.auto_id_with(("scrub", label));
        let sense = if enabled {
            egui::Sense::drag()
        } else {
            egui::Sense::hover()
        };
        let r = ui.interact(lrect, id, sense);
        if enabled && (r.hovered() || r.dragged()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let dx = r.drag_delta().x as f64;
        if dx != 0.0 {
            v = (v + dx * speed).clamp(*range.start(), *range.end());
        }
        value_rect.min.x = lrect.max.x - 2.0;
        scrubbed = Some(r);
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(value_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.visuals_mut().button_frame = false;
    child.visuals_mut().extreme_bg_color = egui::Color32::TRANSPARENT;
    child.visuals_mut().selection.stroke = egui::Stroke::NONE;
    child.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
    child.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;
    child.spacing_mut().interact_size = value_rect.size();
    child.spacing_mut().button_padding.x = 0.0;
    let mut typed = false;
    let r = if mode.mixed {
        // A mixed field has no number to drag from: an empty text field, whose entry sets
        // every layer.
        let id = child.auto_id_with("mixed");
        let mut buf = child
            .data_mut(|d| d.get_temp::<String>(id))
            .unwrap_or_default();
        let r = child.add(
            egui::TextEdit::singleline(&mut buf)
                .id(id)
                .frame(egui::Frame::NONE)
                .hint_text(RichText::new("Mixed").color(p.secondary))
                .vertical_align(egui::Align::Center)
                .min_size(egui::vec2(child.available_width(), FIELD_H))
                .desired_width(child.available_width()),
        );
        if r.has_focus() {
            child.data_mut(|d| d.insert_temp(id, buf.clone()));
        } else if r.lost_focus() {
            child.data_mut(|d| d.remove::<String>(id));
            let cancelled = child.input(|i| i.key_pressed(egui::Key::Escape));
            if !cancelled && let Some(n) = parse_num(&buf, suffix, mode.auto_zero) {
                v = n.clamp(*range.start(), *range.end());
                typed = true;
            }
        }
        r
    } else {
        let auto = mode.auto_zero;
        let sfx = suffix.to_string();
        let shown_suffix = if auto && value == 0.0 { "" } else { suffix };
        let mut dv = egui::DragValue::new(&mut v)
            .speed(speed)
            .range(range.clone())
            .max_decimals(2)
            .suffix(shown_suffix);
        if auto {
            dv = dv
                .custom_formatter(|n, _| num_text(n, true))
                .custom_parser(move |s| parse_num(s, &sfx, true));
        }
        child.add(dv)
    };
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            theme::CONTROL_RADIUS,
            egui::Stroke::new(1.0, p.focus),
            egui::StrokeKind::Inside,
        );
    }
    seal_on_release(ed, &r);
    if let Some(s) = &scrubbed {
        seal_on_release(ed, s);
    }
    (typed || v != value).then_some(v)
}

fn color_button(ui: &mut Ui, ed: &mut Editor, c: Color) -> Option<Color> {
    let mut c2 = c32(c);
    let r = ui.color_edit_button_srgba(&mut c2);
    seal_on_release(ed, &r);
    (r.changed() && from32(c2) != c).then(|| from32(c2))
}

/// The width of the opacity field that ends a color row.
const ALPHA_W: f32 = 58.0;

/// Paint types a fill's swatch popup can switch between, as Figma's picker does.
const PAINT_KINDS: [(u8, &str); 4] = [(0, "Solid"), (1, "Linear"), (2, "Radial"), (3, "Image")];

/// What a color row changed.
#[derive(Default)]
pub(super) struct ColorEdit {
    pub color: Option<Color>,
    /// A paint type picked in the swatch popup (fills only).
    pub kind: Option<u8>,
}

/// A color row as in Figma: one field with a swatch and an editable hex value, then the
/// color's opacity in percent. `width` covers both. The swatch opens a picker; for fills
/// (`kind` set) the picker starts with the paint types.
pub(super) fn color_chip(
    ui: &mut Ui,
    ed: &mut Editor,
    c: Color,
    width: f32,
    kind: Option<u8>,
) -> ColorEdit {
    color_chip_with(ui, ed, c, width, kind, ChipMixed::default())
}

/// Which parts of a color row differ across the selection.
#[derive(Clone, Copy, Default)]
pub(super) struct ChipMixed {
    /// The color: a "Mixed" swatch and an empty hex field.
    pub color: bool,
    /// The opacity field.
    pub alpha: bool,
}

/// [`color_chip`] for a selection whose colors may differ.
pub(super) fn color_chip_with(
    ui: &mut Ui,
    ed: &mut Editor,
    c: Color,
    width: f32,
    kind: Option<u8>,
    mix: ChipMixed,
) -> ColorEdit {
    let mut out = ColorEdit::default();
    let hex_w = (width - ALPHA_W - GAP).max(60.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(hex_w, FIELD_H), egui::Sense::hover());
    let p = theme::pal(ui);
    ui.painter().rect(
        rect,
        theme::CONTROL_RADIUS,
        p.control,
        egui::Stroke::new(1.0, p.control_border),
        egui::StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 6.0;
    let (sw, resp) = child.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
    if mix.color {
        // A split swatch: two grays with a slash, since there is no single color to show.
        child.painter().rect_filled(sw, 3.0, p.control_border);
        child.painter().line_segment(
            [sw.left_bottom(), sw.right_top()],
            egui::Stroke::new(1.5, p.secondary),
        );
    } else {
        egui::color_picker::show_color_at(child.painter(), c32(c), sw);
    }
    child.painter().rect_stroke(
        sw,
        3.0,
        egui::Stroke::new(1.0, p.control_border),
        egui::StrokeKind::Inside,
    );
    let resp = resp.on_hover_text("Edit color");
    egui::Popup::menu(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            if let Some(k) = kind {
                ui.horizontal(|ui| {
                    for (v, l) in PAINT_KINDS {
                        if ui.selectable_label(k == v, l).clicked() && k != v {
                            out.kind = Some(v);
                        }
                    }
                });
                ui.separator();
            }
            let mut cc = c32(c);
            if egui::color_picker::color_picker_color32(
                ui,
                &mut cc,
                egui::color_picker::Alpha::OnlyBlend,
            ) && from32(cc) != c
            {
                out.color = Some(from32(cc));
            }
            if ui.input(|i| i.pointer.any_released()) {
                ed.history.seal();
            }
        });
    // The hex text keeps what is typed while focused and applies it on Enter or blur.
    let id = child.auto_id_with("hex");
    // RGB only: the opacity field beside it shows the alpha.
    let hex = if mix.color {
        String::new()
    } else {
        format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    };
    let mut buf = if child.memory(|m| m.has_focus(id)) {
        child
            .data_mut(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| hex.clone())
    } else {
        hex
    };
    let r = child.add(
        egui::TextEdit::singleline(&mut buf)
            .id(id)
            .frame(egui::Frame::NONE)
            .char_limit(9)
            .hint_text(RichText::new("Mixed").color(p.secondary))
            .desired_width(child.available_width()),
    );
    if r.has_focus() {
        child.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    let typed = buf.trim().trim_start_matches('#');
    if r.lost_focus()
        && let Some(mut nc) = Color::from_hex(&format!("#{typed}"))
    {
        if typed.len() == 6 {
            nc.a = c.a;
        }
        if nc != c {
            out.color = Some(nc);
        }
    }
    let alpha = c.a as f64 / 255.0 * 100.0;
    let mode = NumMode {
        mixed: mix.alpha,
        ..Default::default()
    };
    if let Some(v) = num_input_with(
        ui,
        ed,
        "",
        "%",
        mode,
        alpha.round(),
        1.0,
        0.0..=100.0,
        ALPHA_W,
    ) {
        let mut nc = out.color.unwrap_or(c);
        nc.a = (v / 100.0 * 255.0).round() as u8;
        out.color = Some(nc);
    }
    out
}

pub(super) fn combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    current: T,
    options: &[(T, &str)],
    width: f32,
) -> Option<T> {
    combo_mixed(ui, id, current, options, width, false)
}

/// [`combo`] that reads "Mixed" when the selection differs. Picking any option sets every
/// layer, even the one that equals the first layer's value.
pub(super) fn combo_mixed<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    current: T,
    options: &[(T, &str)],
    width: f32,
    mixed: bool,
) -> Option<T> {
    let mut picked = None;
    let label = if mixed {
        "Mixed"
    } else {
        options
            .iter()
            .find(|(o, _)| *o == current)
            .map_or("—", |(_, l)| *l)
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(width)
        .show_ui(ui, |ui| {
            for (o, l) in options {
                if ui.selectable_label(!mixed && *o == current, *l).clicked()
                    && (mixed || *o != current)
                {
                    picked = Some(*o);
                }
            }
        });
    picked
}

pub(super) fn separator(ui: &mut Ui) {
    ui.add_space(6.0);
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(
        r.x_range(),
        r.top(),
        egui::Stroke::new(1.0, theme::pal(ui).separator),
    );
    ui.add_space(8.0);
}

fn icon_btn(ui: &mut Ui, icon: theme::Icon, on: bool, tip: &str) -> bool {
    theme::icon_button(ui, icon, 24.0, on)
        .on_hover_text(tip)
        .clicked()
}

fn icon_toggle(ui: &mut Ui, label: &str, on: bool, tip: &str) -> bool {
    ui.add(
        egui::Button::selectable(
            on,
            RichText::new(label).font(theme::semibold(theme::CONTROL_LABEL)),
        )
        .min_size(egui::vec2(24.0, 20.0)),
    )
    .on_hover_text(tip)
    .clicked()
}

pub(super) fn tokens_panel(ui: &mut Ui, ed: &mut Editor) {
    egui::ScrollArea::vertical()
        .id_salt("workspace-tokens")
        .auto_shrink(false)
        .show(ui, |ui| tokens::section(ui, ed));
}

pub fn panel(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let spacing = ui.spacing_mut();
            spacing.item_spacing.y = 6.0;
            spacing.interact_size.y = FIELD_H;
            spacing.button_padding = FIELD_PADDING.sum() * 0.5;
            let ids = ed.top_selection();
            if ids.is_empty() {
                page_section(ui, ed, st.uses_light_canvas(ui.ctx()));
                separator(ui);
                nothing_selected(ui, ed);
                separator(ui);
                tokens::section(ui, ed);
                export_section(ui, ed, st);
                return;
            }
            let first = ed.doc.get(ids[0]).cloned().unwrap();
            // Section order follows Figma's UI3 Design panel: header, Position, Layout
            // (auto layout included), Typography, Appearance, Fill, Stroke, then the tool-specific
            // sections and Export.
            header(ui, ed, &ids, &first);
            if ids.len() == 1 {
                super::prototype::section(ui, ed, first.id, &mut st.prototype_state);
            }
            separator(ui);
            position(ui, ed, &ids, &first);
            separator(ui);
            layout_section(ui, ed, &ids, &first);
            if matches!(first.kind, NodeKind::Text { .. }) {
                separator(ui);
                text_section(ui, ed, &ids, &first);
            }
            separator(ui);
            appearance(ui, ed, &ids, &first);
            if crate::render::draw::is_area(&first)
                && !matches!(first.kind, NodeKind::Stroke { .. })
            {
                separator(ui);
                fills(ui, ed, &ids, &first);
            }
            if !matches!(
                first.kind,
                NodeKind::Text { .. } | NodeKind::Stroke { .. } | NodeKind::Group
            ) {
                separator(ui);
                stroke(ui, ed, &ids, &first);
                effects::side_colors(ui, ed, &ids, &first);
            }
            if matches!(first.kind, NodeKind::Text { .. }) {
                separator(ui);
                effects::text_stroke_section(ui, ed, &ids, &first);
            }
            // Outline and shadows follow Paper's panel order: after the border.
            if crate::render::draw::is_area(&first)
                && !matches!(first.kind, NodeKind::Stroke { .. })
            {
                separator(ui);
                outline_section(ui, ed, &ids, &first);
                separator(ui);
                shadow_section(ui, ed, &ids, &first, false);
                separator(ui);
                shadow_section(ui, ed, &ids, &first, true);
            }
            if matches!(first.kind, NodeKind::Text { .. } | NodeKind::Group) {
                separator(ui);
                shadow_section(ui, ed, &ids, &first, false);
                separator(ui);
                shadow_section(ui, ed, &ids, &first, true);
            }
            separator(ui);
            filters::section(ui, ed, &ids, &first);
            if matches!(first.kind, NodeKind::Connector { .. }) {
                separator(ui);
                arrow_section(ui, ed, &ids, &first);
            }
            if matches!(first.kind, NodeKind::Sticky { .. }) {
                separator(ui);
                sticky_section(ui, ed, &ids, &first);
            }
            if !matches!(
                first.kind,
                NodeKind::Text { .. }
                    | NodeKind::Stroke { .. }
                    | NodeKind::Group
                    | NodeKind::Sticky { .. }
            ) {
                separator(ui);
                sketch_section(ui, ed, &ids, &first);
            }
            other_styles::section(ui, ed, &ids, &first);
            if first.is_frame() {
                separator(ui);
                guides::section(ui, ed, &ids, &first);
            }
            separator(ui);
            export_section(ui, ed, st);
            // Video export of the selected layer, as in Paper's panel after Export.
            separator(ui);
            super::video::video_section(ui, ed, st);
        });
}

/// FigJam/Excalidraw-style sticky colours.
pub const STICKY_COLORS: [Color; 6] = [
    Color::rgb(0xff, 0xdf, 0x6b),
    Color::rgb(0xff, 0xb8, 0xa8),
    Color::rgb(0xb5, 0xe6, 0xa2),
    Color::rgb(0xa8, 0xd8, 0xff),
    Color::rgb(0xd7, 0xc2, 0xff),
    Color::rgb(0xe8, 0xe8, 0xec),
];

fn swatches(ui: &mut Ui, current: Color) -> Option<Color> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for c in STICKY_COLORS {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
            ui.painter().rect_filled(r, theme::CONTROL_RADIUS, c32(c));
            if c == current {
                ui.painter().rect_stroke(
                    r,
                    theme::CONTROL_RADIUS,
                    egui::Stroke::new(2.0, theme::accent()),
                    egui::StrokeKind::Outside,
                );
            }
            if resp.clicked() {
                out = Some(c);
            }
        }
    });
    out
}

fn sticky_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    ui.label(title_text("Sticky note"));
    let cur = first.style.fill().unwrap_or(STICKY_COLORS[0]);
    if let Some(c) = swatches(ui, cur) {
        apply_unlinking(ed, "fill", ids, &["background"], |n| {
            n.style.set_fill(Some(c))
        });
        ed.sticky_color = c;
    }
    if let NodeKind::Sticky { font_size, .. } = first.kind {
        row(ui, "Font size", |ui| {
            if let Some(v) = num_field(ui, ed, "", font_size, 0.5, 8.0..=200.0, 70.0) {
                apply_unlinking(ed, "font size", ids, &["fontSize"], |n| {
                    if let NodeKind::Sticky { font_size, .. } = &mut n.kind {
                        *font_size = v;
                    }
                });
            }
        });
    }
}

fn arrow_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    use crate::model::{Head, Route};
    let NodeKind::Connector {
        route,
        start_head,
        end_head,
        start,
        end,
        ..
    } = &first.kind
    else {
        return;
    };
    ui.label(title_text("Arrow"));
    let routes = [
        (Route::Straight, "Straight"),
        (Route::Curved, "Curved"),
        (Route::Elbow, "Elbow"),
    ];
    row(ui, "Type", |ui| {
        if let Some(v) = combo(ui, "route", *route, &routes, 96.0) {
            apply(ed, "route", ids, |n| {
                if let NodeKind::Connector { route, points, .. } = &mut n.kind {
                    *route = v;
                    if v != Route::Elbow && points.len() > 2 && v == Route::Straight {
                        let (a, b) = (points[0], *points.last().unwrap());
                        *points = vec![a, b];
                    }
                }
            });
            ed.arrow_route = v;
            // Re-route through the binding logic.
            ed.begin("Change route");
            {
                let mut tx = ed.tx();
                for id in ids {
                    crate::editor::whiteboard::update_connector(&mut tx, *id);
                }
            }
            ed.commit();
        }
    });
    let heads: Vec<(Head, &str)> = Head::ALL.iter().map(|h| (*h, h.label())).collect();
    row(ui, "Heads", |ui| {
        if let Some(v) = combo(ui, "h-start", *start_head, &heads, 72.0) {
            apply(ed, "heads", ids, |n| {
                if let NodeKind::Connector { start_head, .. } = &mut n.kind {
                    *start_head = v;
                }
            });
        }
        if let Some(v) = combo(ui, "h-end", *end_head, &heads, 72.0) {
            apply(ed, "heads", ids, |n| {
                if let NodeKind::Connector { end_head, .. } = &mut n.kind {
                    *end_head = v;
                }
            });
        }
    });
    let bound = |b: &Option<crate::model::Binding>| {
        b.and_then(|b| ed.doc.get(b.node).map(|n| n.name.clone()))
            .unwrap_or_else(|| "—".into())
    };
    ui.label(
        RichText::new(format!("Connects {} → {}", bound(start), bound(end)))
            .size(theme::SECONDARY)
            .color(theme::pal(ui).secondary),
    );
}

fn sketch_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    use crate::model::rough::{FillStyle, Rough};
    ui.horizontal(|ui| {
        ui.label(title_text("Hand-drawn"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut on = first.style.rough.is_some();
            if ui
                .checkbox(&mut on, "")
                .on_hover_text("Sketchy rough.js-style lines (⌘⌥H)")
                .changed()
            {
                ed.toggle_sketch();
            }
        });
    });
    let Some(r) = first.style.rough else { return };
    let levels = [(0u8, "Architect"), (1, "Artist"), (2, "Cartoonist")];
    let cur = r.roughness.round().clamp(0.0, 2.0) as u8;
    row(ui, "Sloppiness", |ui| {
        if let Some(v) = combo(ui, "rough", cur, &levels, 96.0) {
            apply(ed, "rough", ids, |n| {
                if let Some(r) = &mut n.style.rough {
                    r.roughness = v as f64;
                }
            });
        }
    });
    let fills: Vec<(FillStyle, &str)> = FillStyle::ALL.iter().map(|f| (*f, f.label())).collect();
    row(ui, "Fill style", |ui| {
        if let Some(v) = combo(ui, "fillstyle", r.fill_style, &fills, 96.0) {
            apply(ed, "rough", ids, |n| {
                if let Some(r) = &mut n.style.rough {
                    r.fill_style = v;
                }
            });
        }
    });
    if ui
        .small_button("New wobble")
        .on_hover_text("Re-roll the random seed")
        .clicked()
    {
        apply(ed, "rough", ids, |n| {
            if let Some(r) = &mut n.style.rough {
                *r = Rough {
                    seed: r.seed.wrapping_mul(1103515245).wrapping_add(12345) | 1,
                    ..*r
                };
            }
        });
    }
}

/// Export settings and button, like Figma's Export section.
fn export_section(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    use crate::io::export::{Format, Scope};
    ui.label(title_text("Export"));
    let spec = &mut st.export;
    ui.horizontal(|ui| {
        let fmts: Vec<(Format, &str)> = Format::ALL
            .iter()
            .map(|f| {
                (
                    *f,
                    match f {
                        Format::Png => "PNG",
                        Format::Svg => "SVG",
                        Format::Pdf => "PDF",
                    },
                )
            })
            .collect();
        if let Some(v) = combo(ui, "exp-format", spec.format, &fmts, 64.0) {
            spec.format = v;
        }
        if spec.format == Format::Png {
            let scales = [(1u8, "1x"), (2, "2x"), (3, "3x"), (4, "4x")];
            if let Some(v) = combo(ui, "exp-scale", spec.scale as u8, &scales, 48.0) {
                spec.scale = v as f64;
            }
        }
    });
    let scopes: Vec<(Scope, &str)> = Scope::ALL.iter().map(|s| (*s, s.label())).collect();
    row(ui, "Export", |ui| {
        if let Some(v) = combo(ui, "exp-scope", spec.scope, &scopes, 110.0) {
            spec.scope = v;
        }
    });
    if spec.format != Format::Svg || spec.transparent {
        ui.checkbox(&mut spec.transparent, "Transparent background");
    }
    let what = match (spec.scope, ed.top_selection().len()) {
        (Scope::Selection, 0) => format!("page “{}”", ed.page_name()),
        (Scope::Selection, 1) => ed
            .doc
            .get(ed.top_selection()[0])
            .map_or("selection".into(), |n| format!("“{}”", n.name)),
        (Scope::Selection, n) => format!("{n} layers"),
        (Scope::Frames, _) => "each frame".into(),
        (Scope::Page, _) => format!("page “{}”", ed.page_name()),
        (Scope::AllPages, _) => format!("{} pages", ed.pages.len()),
    };
    if ui
        .add(
            egui::Button::new(format!("Export {what}…"))
                .min_size(egui::vec2(ui.available_width(), 24.0)),
        )
        .clicked()
    {
        ed.requests.push(AppRequest::Export(*spec));
    }
    ui.horizontal(|ui| {
        if ui.small_button("Copy as PNG").clicked() {
            ed.run(crate::editor::shortcuts::Action::CopyAsPng);
        }
        if ui.small_button("Copy as SVG").clicked() {
            ed.run(crate::editor::shortcuts::Action::CopyAsSvg);
        }
    });
}

fn nothing_selected(ui: &mut Ui, ed: &mut Editor) {
    ui.label(title_text("New shapes"));
    let mut sketch = ed.sketch.is_some();
    if ui.checkbox(&mut sketch, "Hand-drawn style").changed() {
        ed.toggle_sketch();
    }
    let routes = [
        (crate::model::Route::Straight, "Straight"),
        (crate::model::Route::Curved, "Curved"),
        (crate::model::Route::Elbow, "Elbow"),
    ];
    row(ui, "Arrows", |ui| {
        if let Some(v) = combo(ui, "new-route", ed.arrow_route, &routes, 96.0) {
            ed.arrow_route = v;
        }
    });
    row(ui, "Sticky", |ui| {
        if let Some(c) = swatches(ui, ed.sticky_color) {
            ed.sticky_color = c;
        }
    });
    separator(ui);
    ui.label(title_text("Pencil"));
    row(ui, "Width", |ui| {
        compact_slider(ui, "Width", &mut ed.ink_width, 0.5..=24.0, 0.1);
    });
    row(ui, "Smoothing", |ui| {
        compact_slider(ui, "Smoothing", &mut ed.ink_smoothing, 0.0..=1.0, 0.01);
    });
    row(ui, "Color", |ui| {
        let mut c = c32(ed.ink_color);
        if ui.color_edit_button_srgba(&mut c).changed() {
            ed.ink_color = from32(c);
        }
    });
}

fn compact_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) {
    const THUMB: egui::Vec2 = egui::vec2(16.0, 8.0);
    let p = theme::pal(ui);
    let response = ui
        .scope(|ui| {
            let style = ui.style_mut();
            style.spacing.slider_rail_height = 0.0;
            for visuals in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
            ] {
                visuals.bg_fill = egui::Color32::TRANSPARENT;
                visuals.fg_stroke = egui::Stroke::NONE;
            }
            ui.add(
                egui::Slider::new(value, range.clone())
                    .show_value(false)
                    .trailing_fill(false)
                    .handle_shape(egui::style::HandleShape::Rect { aspect_ratio: 0.0 }),
            )
        })
        .inner;
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), *value, label));
    let left = response.rect.left_center();
    let right = response.rect.right_center();
    let progress = ((*value - range.start()) / (range.end() - range.start())) as f32;
    let center = left.lerp(right, progress.clamp(0.0, 1.0));
    let painter = ui.painter();
    painter.line_segment([left, right], egui::Stroke::new(2.0, p.control_border));
    painter.line_segment([left, center], egui::Stroke::new(2.0, p.primary));
    painter.rect_filled(
        egui::Rect::from_center_size(center, THUMB),
        1.0,
        if response.has_focus() || response.dragged() {
            p.text
        } else {
            p.icon
        },
    );
    ui.add_sized(
        egui::vec2(0.0, theme::COMPACT_ROW_HEIGHT),
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .max_decimals(2),
    );
}

/// What a click on empty canvas shows: the page's name and canvas color.
fn page_section(ui: &mut Ui, ed: &mut Editor, light_canvas: bool) {
    ui.label(title_text("Page"));
    row(ui, "Name", |ui| {
        let mut name = ed.page_name().to_string();
        if ui.text_edit_singleline(&mut name).changed() {
            let i = ed.active_page;
            ed.rename_page(i, &name);
        }
    });
    row(ui, "Color", |ui| {
        let (shown, _) = crate::render::scene::canvas_colors(ed.doc.background, light_canvas);
        let mut rgb = [shown.r, shown.g, shown.b];
        let r = ui
            .color_edit_button_srgb(&mut rgb)
            .on_hover_text("Canvas color for this page");
        if r.changed() {
            ed.set_page_background(Some(Color::rgb(rgb[0], rgb[1], rgb[2])));
        }
        seal_on_release(ed, &r);
        // The text lives in egui memory while the field has focus, so typing isn't
        // replaced by the current color every frame.
        let hex = shown.to_hex();
        let draft = egui::Id::new("page-color-hex");
        let mut text = ui
            .data(|d| d.get_temp::<String>(draft))
            .unwrap_or_else(|| hex.clone());
        let field = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(draft.with("field"))
                .margin(FIELD_PADDING)
                .horizontal_align(egui::Align::Center)
                .vertical_align(egui::Align::Center)
                .min_size(egui::vec2(0.0, theme::COMPACT_ROW_HEIGHT))
                .font(egui::TextStyle::Monospace)
                .desired_width(64.0),
        );
        if field.has_focus() {
            ui.data_mut(|d| d.insert_temp(draft, text.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(draft));
        }
        if field.lost_focus() {
            let typed = text.trim();
            let typed = typed.strip_prefix('#').unwrap_or(typed);
            if let Some(c) = Color::from_hex(&format!("#{typed}"))
                && Color::rgb(c.r, c.g, c.b) != shown
            {
                ed.set_page_background(Some(Color::rgb(c.r, c.g, c.b)));
                ed.history.seal();
            }
        }
        if ed.doc.background.is_some()
            && ui
                .small_button("Reset")
                .on_hover_text("Follow the app's canvas color")
                .clicked()
        {
            ed.set_page_background(None);
            ed.history.seal();
        }
    });
    ui.label(
        RichText::new(format!("{} layers", ed.doc.nodes.len()))
            .size(theme::SECONDARY)
            .color(theme::pal(ui).secondary),
    );
}

fn header(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    if ids.len() > 1 {
        ui.label(title_text(format!("{} layers", ids.len())));
        ui.horizontal_wrapped(|ui| {
            for op in [
                BoolOp::Union,
                BoolOp::Subtract,
                BoolOp::Intersect,
                BoolOp::Exclude,
            ] {
                if ui.small_button(op.label()).clicked() {
                    ed.boolean(op);
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.small_button("Group").clicked() {
                ed.group_selection();
            }
            if ui.small_button("Frame").clicked() {
                ed.run(crate::editor::shortcuts::Action::WrapInFrame);
            }
            if ui.small_button("Component").clicked() {
                ed.create_component();
            }
        });
        return;
    }
    let kind = if first.component {
        "Component"
    } else if ed.is_instance_root(first.id) {
        "Instance"
    } else {
        first.kind.type_name()
    };
    ui.label(title_text(format!("{kind} · {}", first.name)));
    ui.horizontal_wrapped(|ui| {
        if first.component {
            if ui.small_button("Create instance").clicked() {
                ed.instance_of_selection();
            }
        } else if ed.is_instance_root(first.id) {
            if ui.small_button("Go to main").clicked() {
                ed.go_to_main();
            }
            if ui.small_button("Detach").clicked() {
                ed.detach_instance();
            }
        } else if (first.is_frame() || first.is_group())
            && ui.small_button("Create component").clicked()
        {
            ed.create_component();
        }
        if first.instance.is_some()
            && first
                .instance
                .as_ref()
                .is_some_and(|l| !l.overrides.is_empty())
            && ui.small_button("Reset overrides").clicked()
        {
            ed.reset_overrides();
        }
        if first.is_container()
            && !first.children.is_empty()
            && ui.small_button("Ungroup").clicked()
        {
            ed.ungroup_selection();
        }
        if !first.is_container()
            && !matches!(first.kind, NodeKind::Path { .. })
            && ui.small_button("Flatten").clicked()
        {
            ed.flatten_selection();
        }
        if matches!(first.kind, NodeKind::Path { .. }) && ui.small_button("Edit points").clicked() {
            ed.start_path_edit(first.id);
        }
    });
    if let Some(l) = &first.instance
        && !l.overrides.is_empty()
    {
        ui.label(
            RichText::new(format!("Overrides: {}", l.overrides.join(", ")))
                .size(theme::SECONDARY)
                .color(theme::pal(ui).secondary),
        );
    }
}

fn align_row(ui: &mut Ui, ed: &mut Editor) {
    use theme::Icon as I;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (icon, axis, to, tip) in [
            (I::AlignLeft, 0, 0.0, "Align left (⌥A)"),
            (I::AlignHCenter, 0, 0.5, "Align horizontal centers (⌥H)"),
            (I::AlignRight, 0, 1.0, "Align right (⌥D)"),
            (I::AlignTop, 1, 0.0, "Align top (⌥W)"),
            (I::AlignVCenter, 1, 0.5, "Align vertical centers (⌥V)"),
            (I::AlignBottom, 1, 1.0, "Align bottom (⌥S)"),
        ] {
            if icon_btn(ui, icon, false, tip) {
                ed.align(axis, to);
            }
        }
        ui.add_space(8.0);
        if icon_btn(
            ui,
            I::DistributeH,
            false,
            "Distribute horizontal spacing (⌥⇧H)",
        ) {
            ed.distribute(0);
        }
        if icon_btn(
            ui,
            I::DistributeV,
            false,
            "Distribute vertical spacing (⌥⇧V)",
        ) {
            ed.distribute(1);
        }
    });
}

/// Position: alignment, X and Y, and the constraints a child of a frame resizes by.
fn position(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    section_header(ui, "Position", |_| {});
    align_row(ui, ed);
    if ids.len() == 1 {
        let r = first.rect;
        grid_row(ui, |ui| {
            let w = cols(ui, 2);
            if let Some(v) = num_field(ui, ed, "X", r.x, 1.0, f64::MIN..=f64::MAX, w) {
                apply(ed, "x", ids, |n| n.rect.x = v);
            }
            if let Some(v) = num_field(ui, ed, "Y", r.y, 1.0, f64::MIN..=f64::MAX, w) {
                apply(ed, "y", ids, |n| n.rect.y = v);
            }
        });
    }
    let parent = first.parent.and_then(|p| ed.doc.get(p)).cloned();
    let in_auto = parent.as_ref().is_some_and(|p| p.layout.is_some());
    let constrained =
        parent.as_ref().is_some_and(|p| p.is_frame()) && (!in_auto || first.layout_child.absolute);
    if constrained {
        let opts_h = [
            (Constraint::Min, "Left"),
            (Constraint::Max, "Right"),
            (Constraint::Stretch, "Left & right"),
            (Constraint::Center, "Center"),
            (Constraint::Scale, "Scale"),
        ];
        let opts_v = [
            (Constraint::Min, "Top"),
            (Constraint::Max, "Bottom"),
            (Constraint::Stretch, "Top & bottom"),
            (Constraint::Center, "Center"),
            (Constraint::Scale, "Scale"),
        ];
        caption(ui, "Constraints");
        grid_row(ui, |ui| {
            let w = cols(ui, 2);
            if let Some(v) = combo(ui, "con-h", first.layout_child.constraints.h, &opts_h, w) {
                apply(ed, "layout", ids, |n| n.layout_child.constraints.h = v);
            }
            if let Some(v) = combo(ui, "con-v", first.layout_child.constraints.v, &opts_v, w) {
                apply(ed, "layout", ids, |n| n.layout_child.constraints.v = v);
            }
        });
    }
}

/// A small secondary caption above a row, for controls without room for an inline label.
fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(theme::SECONDARY)
            .color(theme::pal(ui).secondary),
    );
}

/// Layout, as in Figma UI3: auto layout (direction, alignment, gap, padding) when the frame
/// has it, then size, resizing, shape parameters and clipping. "+" adds auto layout to any
/// selection (a frame gets it directly; other layers are wrapped in a new frame).
fn layout_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let auto = (ids.len() == 1).then_some(first.layout).flatten();
    let title = if auto.is_some() {
        "Auto layout"
    } else {
        "Layout"
    };
    section_header(ui, title, |ui| {
        if auto.is_some() {
            if add_remove(ui, false, "Remove auto layout (⌥⇧A)") {
                ed.remove_auto_layout();
            }
        } else if add_remove(ui, true, "Add auto layout (⇧A)") {
            ed.add_auto_layout();
        }
    });
    if let Some(l) = auto {
        auto_layout_direction(ui, ed, ids, &l);
    }
    if ids.len() == 1 {
        let r = first.rect;
        grid_row(ui, |ui| {
            let w = cols(ui, 2);
            if let Some(v) = num_field(ui, ed, "W", r.w, 1.0, 0.0..=1e6, w) {
                resize(ed, ids[0], v2(v, r.h));
            }
            let text = matches!(first.kind, NodeKind::Text { .. });
            ui.add_enabled_ui(!text, |ui| {
                if let Some(v) = num_field(ui, ed, "H", r.h, 1.0, 0.0..=1e6, w) {
                    resize(ed, ids[0], v2(r.w, v));
                }
            });
        });
    }
    child_layout(ui, ed, ids, first);
    match first.kind {
        NodeKind::Polygon { sides } => {
            grid_row(ui, |ui| {
                let w = cols(ui, 2);
                if let Some(v) = num_field(ui, ed, "Sides", sides as f64, 0.1, 3.0..=60.0, w) {
                    apply(ed, "sides", ids, |n| {
                        if let NodeKind::Polygon { sides } = &mut n.kind {
                            *sides = v.round() as u32;
                        }
                    });
                }
            });
        }
        NodeKind::Star { points, inner } => {
            grid_row(ui, |ui| {
                let w = cols(ui, 2);
                if let Some(v) = num_field(ui, ed, "Points", points as f64, 0.1, 3.0..=60.0, w) {
                    apply(ed, "points", ids, |n| {
                        if let NodeKind::Star { points, .. } = &mut n.kind {
                            *points = v.round() as u32;
                        }
                    });
                }
                if let Some(v) = num_input(ui, ed, "Ratio", "%", inner * 100.0, 0.5, 1.0..=100.0, w)
                {
                    apply(ed, "ratio", ids, |n| {
                        if let NodeKind::Star { inner, .. } = &mut n.kind {
                            *inner = v / 100.0;
                        }
                    });
                }
            });
        }
        _ => {}
    }
    if let Some(l) = auto {
        auto_layout(ui, ed, ids, first, &l);
    }
    if let NodeKind::Frame { clip } = first.kind {
        let mut c = clip;
        if ui.checkbox(&mut c, "Clip content").changed() {
            apply(ed, "clip", ids, |n| n.kind = NodeKind::Frame { clip: c });
        }
    }
}

/// Resize through the layout engine so constraints and auto layout follow.
fn resize(ed: &mut Editor, id: NodeId, size: crate::geom::V2) {
    let key = format!("size:{id:?}");
    ed.begin_coalescing("Resize", Some(&key));
    {
        let mut tx = ed.tx();
        let tx = &mut tx;
        let old = tx.doc().get(id).unwrap().rect;
        let new = crate::geom::Rect::new(old.x, old.y, size.x.max(0.0), size.y.max(0.0));
        let n = tx.node_mut(id).unwrap();
        n.set_rect_scaling(new);
        if (new.w - old.w).abs() > 1e-9 {
            n.layout_child.sizing[0] = Sizing::Fixed;
        }
        if (new.h - old.h).abs() > 1e-9 {
            n.layout_child.sizing[1] = Sizing::Fixed;
        }
        crate::layout::resize_children(tx, id, old, new);
    }
    ed.mark_overrides(&[id], "size");
    ed.fit_text(id);
    ed.commit();
}

/// Fixed / Hug / Fill per axis, and whether the layer opts out of its parent's auto layout.
fn child_layout(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let parent = first.parent.and_then(|p| ed.doc.get(p)).cloned();
    let in_auto = parent.as_ref().is_some_and(|p| p.layout.is_some());
    let mut opts = vec![(Sizing::Fixed, "Fixed")];
    if first.layout.is_some() || matches!(first.kind, NodeKind::Text { .. }) {
        opts.push((Sizing::Hug, "Hug"));
    }
    if in_auto && !first.layout_child.absolute {
        opts.push((Sizing::Fill, "Fill"));
    }
    let show_sizing = first.layout.is_some() || (in_auto && !first.layout_child.absolute);
    if show_sizing {
        caption(ui, "Resizing");
        grid_row(ui, |ui| {
            let w = cols(ui, 2);
            for axis in 0..2 {
                let axis_opts: Vec<(Sizing, String)> = opts
                    .iter()
                    .map(|(s, l)| (*s, format!("{} {l}", ["W", "H"][axis])))
                    .collect();
                let axis_opts: Vec<(Sizing, &str)> =
                    axis_opts.iter().map(|(s, l)| (*s, l.as_str())).collect();
                if let Some(v) = combo(
                    ui,
                    &format!("sizing{axis}"),
                    first.layout_child.sizing[axis],
                    &axis_opts,
                    w,
                ) {
                    apply(ed, "layout", ids, |n| {
                        n.layout_child.sizing[axis] = v;
                        if let NodeKind::Text { auto_width, .. } = &mut n.kind
                            && axis == 0
                        {
                            *auto_width = v == Sizing::Hug;
                        }
                    });
                }
            }
        });
    }
    if in_auto {
        let mut abs = first.layout_child.absolute;
        if ui.checkbox(&mut abs, "Ignore auto layout").changed() {
            apply(ed, "layout", ids, |n| n.layout_child.absolute = abs);
        }
    }
}

fn set_layout(ed: &mut Editor, ids: &[NodeId], f: impl Fn(&mut AutoLayout)) {
    apply(ed, "layout", ids, |n| {
        if let Some(l) = &mut n.layout {
            f(l);
        }
    });
}

/// Gap and padding can follow spacing tokens; a value typed by hand unlinks them.
fn set_layout_linked(ed: &mut Editor, ids: &[NodeId], prop: &str, f: impl Fn(&mut AutoLayout)) {
    apply_unlinking(ed, "layout", ids, &[prop], |n| {
        if let Some(l) = &mut n.layout {
            f(l);
        }
    });
}

/// Flow direction and wrapping, the first row of an auto layout frame.
fn auto_layout_direction(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], l: &AutoLayout) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let vertical = l.direction == Direction::Vertical;
        if icon_btn(ui, theme::Icon::ArrowDown, vertical, "Vertical layout") {
            set_layout(ed, ids, |l| l.direction = Direction::Vertical);
        }
        if icon_btn(
            ui,
            theme::Icon::ArrowRight,
            !vertical && !l.wrap,
            "Horizontal layout",
        ) {
            set_layout(ed, ids, |l| {
                l.direction = Direction::Horizontal;
                l.wrap = false;
            });
        }
        if icon_btn(ui, theme::Icon::Wrap, !vertical && l.wrap, "Wrap") {
            set_layout(ed, ids, |l| {
                l.direction = Direction::Horizontal;
                l.wrap = true;
            });
        }
    });
}

/// Alignment, gap and padding of an auto layout frame.
fn auto_layout(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node, l: &AutoLayout) {
    let l = *l;
    // Alignment grid on the left; gap and row gap stacked on the right.
    grid_row(ui, |ui| {
        let grid_w = ALIGN_GRID;
        if let Some((main, cross)) = align_grid(ui, &l, grid_w) {
            set_layout(ed, ids, |l| {
                l.align_main = main;
                l.align_cross = cross;
            });
        }
        let w = ui.available_width();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let fw = w - TOKEN_W - FIELD_H - 4.0;
                ui.add_enabled_ui(!l.gap_auto, |ui| {
                    picker::field(ui, ed, ids, first, "gap", fw, |ui, ed| {
                        if let Some(v) = num_field(ui, ed, "Gap", l.gap, 0.5, -1e4..=1e4, fw) {
                            set_layout_linked(ed, ids, "gap", |l| l.gap = v);
                        }
                    });
                });
                if icon_btn(
                    ui,
                    theme::Icon::SpaceBetween,
                    l.gap_auto,
                    "Space between (auto gap)",
                ) {
                    set_layout(ed, ids, |l| l.gap_auto = !l.gap_auto);
                }
            });
            if l.wrap {
                let fw = w - TOKEN_W - FIELD_H - 4.0;
                if let Some(v) = num_field(ui, ed, "Rows", l.cross_gap, 0.5, -1e4..=1e4, fw) {
                    set_layout(ed, ids, |l| l.cross_gap = v);
                }
            }
        });
    });
    // Padding: horizontal and vertical pairs, or all four sides.
    let [t, r, b, lf] = l.padding;
    let split_id = ui.id().with(("pad-split", first.id));
    let split = ui
        .data(|d| d.get_temp::<bool>(split_id))
        .unwrap_or(t != b || r != lf);
    caption(ui, "Padding");
    grid_row(ui, |ui| {
        let avail = ui.available_width() - TOKEN_W - FIELD_H - GAP;
        picker::field(ui, ed, ids, first, "padding", avail, |ui, ed| {
            if split {
                let w = ((avail - GAP * 3.0) / 4.0).floor();
                for (i, p) in ["T", "R", "B", "L"].iter().enumerate() {
                    if let Some(v) = num_field(ui, ed, p, l.padding[i], 0.5, 0.0..=1e4, w) {
                        set_layout_linked(ed, ids, "padding", |l| l.padding[i] = v);
                    }
                }
            } else {
                let w = ((avail - GAP) / 2.0).floor();
                if let Some(v) = num_field(ui, ed, "H", lf, 0.5, 0.0..=1e4, w) {
                    set_layout_linked(ed, ids, "padding", |l| {
                        l.padding[1] = v;
                        l.padding[3] = v;
                    });
                }
                if let Some(v) = num_field(ui, ed, "V", t, 0.5, 0.0..=1e4, w) {
                    set_layout_linked(ed, ids, "padding", |l| {
                        l.padding[0] = v;
                        l.padding[2] = v;
                    });
                }
            }
        });
        if icon_btn(ui, theme::Icon::Corners, split, "Padding per side") {
            ui.data_mut(|d| d.insert_temp(split_id, !split));
        }
    });
}

/// Side of the square alignment box: two field rows and the space between them.
const ALIGN_GRID: f32 = FIELD_H * 2.0 + 6.0;

/// Figma's 3×3 alignment box. Columns are horizontal alignment and rows vertical, mapped to
/// the main and cross axes by the flow direction. Returns the picked (main, cross).
fn align_grid(ui: &mut Ui, l: &AutoLayout, width: f32) -> Option<(Align, Align)> {
    const ALIGNS: [Align; 3] = [Align::Start, Align::Center, Align::End];
    let h = FIELD_H * 2.0 + 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
    let p = theme::pal(ui);
    ui.painter().rect(
        rect,
        theme::CONTROL_RADIUS,
        p.control,
        egui::Stroke::new(1.0, p.control_border),
        egui::StrokeKind::Inside,
    );
    let vertical = l.direction == Direction::Vertical;
    let idx = |a: Align| ALIGNS.iter().position(|x| *x == a).unwrap_or(0);
    let (sel_x, sel_y) = if vertical {
        (idx(l.align_cross), idx(l.align_main))
    } else {
        (idx(l.align_main), idx(l.align_cross))
    };
    let inner = rect.shrink(4.0);
    let cw = inner.width() / 3.0;
    let ch = inner.height() / 3.0;
    let mut out = None;
    for (y, ay) in ALIGNS.into_iter().enumerate() {
        for (x, ax) in ALIGNS.into_iter().enumerate() {
            let cell = egui::Rect::from_min_size(
                inner.min + egui::vec2(cw * x as f32, ch * y as f32),
                egui::vec2(cw, ch),
            );
            let id = ui.id().with(("align-cell", x, y));
            let r = ui.interact(cell, id, egui::Sense::click());
            // With space between, the main axis position is set by the gap, so a whole
            // line of cells is selected.
            let on = if l.gap_auto {
                if vertical { x == sel_x } else { y == sel_y }
            } else {
                x == sel_x && y == sel_y
            };
            let c = cell.center();
            if on {
                // Bars hint at the children's arrangement, like Figma's picker.
                let (bw, bh) = if vertical { (8.0, 2.5) } else { (2.5, 8.0) };
                for k in [-1.0f32, 0.0, 1.0] {
                    let off = if vertical {
                        egui::vec2(0.0, k * 3.5)
                    } else {
                        egui::vec2(k * 3.5, 0.0)
                    };
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(c + off, egui::vec2(bw, bh)),
                        1.0,
                        theme::accent(),
                    );
                }
            } else {
                let col = if r.hovered() { p.text } else { p.tertiary };
                ui.painter().circle_filled(c, 1.5, col);
            }
            let r = r.on_hover_text(match (y, x) {
                (0, 0) => "Top left",
                (0, 1) => "Top center",
                (0, 2) => "Top right",
                (1, 0) => "Left",
                (1, 1) => "Center",
                (1, 2) => "Right",
                (2, 0) => "Bottom left",
                (2, 1) => "Bottom center",
                _ => "Bottom right",
            });
            if r.clicked() {
                out = Some(if vertical { (ay, ax) } else { (ax, ay) });
            }
        }
    }
    out
}

/// The "+" / "−" button at the right of a section header.
pub(super) fn add_remove(ui: &mut Ui, add: bool, tip: &str) -> bool {
    let icon = if add {
        theme::Icon::Plus
    } else {
        theme::Icon::Minus
    };
    theme::icon_button(ui, icon, FIELD_H, false)
        .on_hover_text(tip)
        .clicked()
}

fn text_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let NodeKind::Text {
        font_size, align, ..
    } = &first.kind
    else {
        return;
    };
    let editing_range = ed.text_selection().is_some();
    ui.horizontal(|ui| {
        ui.set_min_height(FIELD_H);
        ui.label(title_text("Typography"));
        if editing_range {
            ui.label(
                RichText::new("selection")
                    .size(theme::SECONDARY)
                    .color(theme::pal(ui).secondary),
            );
        }
    });
    let cs = ed.current_char_style();
    grid_row(ui, |ui| {
        let w = ui.available_width() - TOKEN_W;
        let c = cs.map(|c| c.color).unwrap_or(Color::INK);
        // Across layers there is no one color; inside a text edit the caret's style rules.
        let across = ed.text_edit.is_none();
        let top = |n: &Node| n.style.fills.last().map(|p| p.preview_color());
        let mix = ChipMixed {
            color: across && mixed(ed, ids, |n| top(n).map(|c| (c.r, c.g, c.b))),
            alpha: across && mixed(ed, ids, |n| top(n).map(|c| c.a)),
        };
        picker::field(ui, ed, ids, first, "color", w, |ui, ed| {
            if let Some(nc) = color_chip_with(ui, ed, c, w, None, mix).color {
                ed.style_text("color", |s| s.color = Some(nc));
            }
        });
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        let size = cs.map_or(*font_size, |c| c.size);
        picker::field(ui, ed, ids, first, "fontSize", w - TOKEN_W, |ui, ed| {
            let mode = NumMode {
                mixed: ed.text_edit.is_none() && mixed(ed, ids, |n| n.kind.font_size()),
                ..Default::default()
            };
            if let Some(v) =
                num_field_with(ui, ed, "Size", mode, size, 0.5, 1.0..=1000.0, w - TOKEN_W)
            {
                ed.style_text("font size", |s| s.size = Some(v));
            }
        });
        let lh = first.text_style.line_height.unwrap_or(0.0) * 100.0;
        let mode = NumMode {
            mixed: mixed(ed, ids, |n| n.text_style.line_height),
            auto_zero: true,
        };
        if let Some(v) = num_input_with(ui, ed, "Line", "%", mode, lh, 1.0, 0.0..=1000.0, w) {
            apply(ed, "line height", ids, |n| {
                n.text_style.line_height = (v > 0.0).then_some(v / 100.0)
            });
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        let mode = NumMode {
            mixed: mixed(ed, ids, |n| n.text_style.letter_spacing),
            ..Default::default()
        };
        if let Some(v) = num_field_with(
            ui,
            ed,
            "Letter",
            mode,
            first.text_style.letter_spacing,
            0.1,
            -50.0..=200.0,
            w,
        ) {
            apply(ed, "letter spacing", ids, |n| {
                n.text_style.letter_spacing = v
            });
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        picker::field(ui, ed, ids, first, "fontWeight", 72.0, |ui, ed| {
            if icon_toggle(ui, "B", cs.is_some_and(|c| c.bold), "Bold (⌘B)") {
                ed.toggle_bold();
            }
        });
        if icon_toggle(ui, "I", cs.is_some_and(|c| c.italic), "Italic (⌘I)") {
            ed.toggle_italic();
        }
        if icon_toggle(ui, "U", cs.is_some_and(|c| c.underline), "Underline (⌘U)") {
            ed.toggle_underline();
        }
        if icon_toggle(ui, "S", cs.is_some_and(|c| c.strike), "Strikethrough (⌘⇧X)") {
            ed.toggle_strike();
        }
        ui.add_space(GAP);
        for (a, ic) in [
            (TextAlign::Left, theme::Icon::AlignLeft),
            (TextAlign::Center, theme::Icon::AlignHCenter),
            (TextAlign::Right, theme::Icon::AlignRight),
        ] {
            if icon_btn(ui, ic, *align == a, "Text alignment") {
                apply(ed, "align", ids, |n| {
                    if let NodeKind::Text { align, .. } = &mut n.kind {
                        *align = a;
                    }
                });
            }
        }
    });
    if ids.len() == 1 && ed.text_edit.is_none() {
        let NodeKind::Text { text, .. } = &first.kind else {
            return;
        };
        let mut t = text.clone();
        let r = ui.add(
            egui::TextEdit::multiline(&mut t)
                .desired_rows(2)
                .margin(FIELD_PADDING)
                .horizontal_align(egui::Align::Center)
                .vertical_align(egui::Align::Center)
                .desired_width(f32::INFINITY),
        );
        if r.changed() {
            apply(ed, "text", ids, |n| {
                if let NodeKind::Text { text, .. } = &mut n.kind {
                    *text = t.clone();
                }
                n.text_style.spans.retain(|s| s.end <= t.chars().count());
            });
        }
        seal_on_release(ed, &r);
    }
}

fn fills(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let fills = first.style.fills.clone();
    let add_fill = |ed: &mut Editor| {
        let c = fills
            .last()
            .map_or(Color::rgb(0xd9, 0xd9, 0xd9), |p| p.preview_color());
        apply_unlinking(ed, "fills", ids, &["background"], |n| {
            n.style.fills.push(Paint::solid(c))
        });
    };
    let mut add = false;
    let title = section_header_add(ui, "Fill", fills.is_empty(), |ui| {
        add = add_remove(ui, true, "Add fill");
    });
    if add || title {
        add_fill(ed);
    }
    if mixed(ed, ids, |n| n.style.fills.clone()) {
        if replace_mixed(ui, "fills") {
            apply_unlinking(ed, "fills", ids, &["background"], |n| {
                n.style.fills = fills.clone()
            });
        }
        return;
    }
    // Top fill first, as in Figma, so a drop on a row's upper half lands above it in paint
    // order (a higher slot).
    let mut moved = None;
    for i in (0..fills.len()).rev() {
        let p = fills[i].clone();
        ui.push_id(i, |ui| {
            reorder::row(
                ui,
                "fills",
                i,
                (i + 1, i),
                fills.len() > 1,
                &mut moved,
                |ui, grip| fill_row(ui, ed, ids, first, i, &p, grip),
            )
        });
    }
    if let Some((from, slot)) = moved {
        apply_unlinking(ed, "fills", ids, &["background"], |n| {
            reorder::move_to_slot(&mut n.style.fills, from, slot)
        });
        ed.history.seal();
    }
}

fn fill_row(
    ui: &mut Ui,
    ed: &mut Editor,
    ids: &[NodeId],
    first: &Node,
    i: usize,
    p: &Paint,
    grip: &reorder::Grip,
) {
    // Any fill edit by hand replaces a color token link (`backgroundColor`, `background`).
    let set = |ed: &mut Editor, np: Paint| {
        apply_unlinking(ed, "fills", ids, &["background"], |n| {
            if let Some(slot) = n.style.fills.get_mut(i) {
                *slot = np.clone();
            }
        });
    };
    grid_row(ui, |ui| {
        grip.show(ui);
        let kinds = [("Solid", 0u8), ("Linear", 1), ("Radial", 2), ("Image", 3)];
        let cur = match p {
            Paint::Solid { .. } => 0,
            Paint::Linear { .. } => 1,
            Paint::Radial { .. } => 2,
            Paint::Image { .. } => 3,
        };
        let opts: Vec<(u8, &str)> = kinds.iter().map(|(l, k)| (*k, *l)).collect();
        let mut picked = None;
        if let Paint::Solid { color } = p {
            // A color token sets the whole fill list, so it is offered for a single fill.
            let token = first.style.fills.len() == 1;
            let w = ui.available_width() - FIELD_H - GAP - if token { TOKEN_W } else { 0.0 };
            let mut solid = |ui: &mut Ui, ed: &mut Editor| {
                let e = color_chip(ui, ed, *color, w, Some(cur));
                if let Some(c) = e.color {
                    set(ed, Paint::solid(c));
                }
                picked = e.kind;
            };
            if token {
                picker::field(ui, ed, ids, first, "backgroundColor", w, &mut solid);
            } else {
                solid(ui, ed);
            }
        } else {
            picked = combo(ui, "kind", cur, &opts, 72.0);
        }
        if let Some(k) = picked {
            let c = p.preview_color();
            let np = match k {
                0 => Paint::solid(c),
                1 => Paint::linear(c, Color::rgba(c.r, c.g, c.b, 0)),
                2 => Paint::radial(c, Color::rgba(c.r, c.g, c.b, 0)),
                _ => {
                    ed.requests.push(AppRequest::ImageFill(ids.to_vec(), i));
                    return;
                }
            };
            set(ed, np);
            return;
        }
        if let Paint::Image {
            mode,
            opacity,
            asset,
        } = p
        {
            let modes = [
                (ImageMode::Fill, "Fill"),
                (ImageMode::Fit, "Fit"),
                (ImageMode::Stretch, "Stretch"),
                (ImageMode::Tile, "Tile"),
            ];
            if let Some(m) = combo(ui, "mode", *mode, &modes, 62.0) {
                set(
                    ed,
                    Paint::Image {
                        asset: asset.clone(),
                        mode: m,
                        opacity: *opacity,
                    },
                );
            }
            if ui.small_button("Replace…").clicked() {
                ed.requests.push(AppRequest::ImageFill(ids.to_vec(), i));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if add_remove(ui, false, "Remove fill") {
                apply_unlinking(ed, "fills", ids, &["background"], |n| {
                    if i < n.style.fills.len() {
                        n.style.fills.remove(i);
                    }
                });
            }
        });
    });
    // Gradient stops and geometry.
    if let Paint::Linear { stops, from, to }
    | Paint::Radial {
        stops,
        center: from,
        radius: to,
    } = p
    {
        let linear = matches!(p, Paint::Linear { .. });
        let rebuild = |stops: Vec<Stop>, a: crate::geom::V2, b: crate::geom::V2| {
            if linear {
                Paint::Linear {
                    stops,
                    from: a,
                    to: b,
                }
            } else {
                Paint::Radial {
                    stops,
                    center: a,
                    radius: b,
                }
            }
        };
        for (si, s) in stops.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_space(LABEL_W * 0.5);
                if let Some(c) = color_button(ui, ed, s.color) {
                    let mut ns = stops.clone();
                    ns[si].color = c;
                    set(ed, rebuild(ns, *from, *to));
                }
                if let Some(v) = num_field(ui, ed, "", s.pos * 100.0, 0.5, 0.0..=100.0, 56.0) {
                    let mut ns = stops.clone();
                    ns[si].pos = v / 100.0;
                    set(ed, rebuild(ns, *from, *to));
                }
                ui.label(RichText::new("%").weak());
                if stops.len() > 2 && ui.small_button("−").clicked() {
                    let mut ns = stops.clone();
                    ns.remove(si);
                    set(ed, rebuild(ns, *from, *to));
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(LABEL_W * 0.5);
            if ui.small_button("+ stop").clicked() {
                let mut ns = stops.clone();
                let c = ns.last().map_or(Color::BLACK, |s| s.color);
                ns.push(Stop { pos: 0.5, color: c });
                ns.sort_by(|a, b| a.pos.total_cmp(&b.pos));
                set(ed, rebuild(ns, *from, *to));
            }
            if linear {
                let d = *to - *from;
                let ang = d.y.atan2(d.x).to_degrees();
                if let Some(v) = num_field(ui, ed, "Angle ", ang, 1.0, -360.0..=360.0, 70.0) {
                    let a = v.to_radians();
                    let half = v2(a.cos(), a.sin()) * 0.5;
                    let c = v2(0.5, 0.5);
                    set(ed, rebuild(stops.clone(), c - half, c + half));
                }
            } else if let Some(v) = num_field(ui, ed, "R ", to.x * 100.0, 0.5, 1.0..=400.0, 70.0) {
                set(ed, rebuild(stops.clone(), *from, v2(v / 100.0, v / 100.0)));
            }
        });
    }
}

fn stroke(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let s = &first.style;
    // Boxes get CSS border vocabulary, as in Paper; other shapes keep "Stroke".
    let boxy = matches!(first.kind, NodeKind::Rect | NodeKind::Frame { .. });
    let mut add = false;
    let mut remove = false;
    let title = section_header_add(
        ui,
        if boxy { "Border" } else { "Stroke" },
        s.stroke.is_none(),
        |ui| {
            if s.stroke.is_some() {
                remove = add_remove(ui, false, "Remove stroke");
            } else {
                add = add_remove(ui, true, "Add stroke");
            }
        },
    );
    if remove {
        apply(ed, "stroke", ids, |n| {
            n.style.stroke = None;
            n.style.stroke_side_colors = None;
        });
    } else if add || title {
        apply(ed, "stroke", ids, |n| n.style.stroke = Some(Color::INK));
    }
    let Some(c) = s.stroke else { return };
    grid_row(ui, |ui| {
        let w = ui.available_width();
        let mix = ChipMixed {
            color: mixed(ed, ids, |n| n.style.stroke.map(|c| (c.r, c.g, c.b))),
            alpha: mixed(ed, ids, |n| n.style.stroke.map(|c| c.a)),
        };
        if let Some(nc) = color_chip_with(ui, ed, c, w, None, mix).color {
            apply(ed, "stroke", ids, |n| n.style.stroke = Some(nc));
        }
    });
    if boxy {
        border_widths(ui, ed, ids, first);
    }
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        let mode = NumMode {
            mixed: mixed(ed, ids, |n| n.style.stroke_width),
            ..Default::default()
        };
        if s.stroke_sides.is_none()
            && let Some(v) =
                num_field_with(ui, ed, "Weight", mode, s.stroke_width, 0.1, 0.0..=500.0, w)
        {
            apply(ed, "stroke width", ids, |n| n.style.stroke_width = v);
        }
        let al = [
            (StrokeAlign::Inside, "Inside"),
            (StrokeAlign::Center, "Center"),
            (StrokeAlign::Outside, "Outside"),
        ];
        // Per-side borders always sit inside the box, as CSS borders do.
        if s.stroke_sides.is_none()
            && let Some(v) = combo(ui, "salign", s.stroke_align, &al, w)
        {
            apply(ed, "stroke align", ids, |n| n.style.stroke_align = v);
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 3);
        let dash_kind = match s.dash.as_slice() {
            [] => 0u8,
            [a, _] if *a <= 2.0 => 2,
            _ => 1,
        };
        let dashes = [(0u8, "Solid"), (1, "Dashed"), (2, "Dotted")];
        if let Some(k) = combo(ui, "dash", dash_kind, &dashes, w) {
            let sw = s.stroke_width.max(1.0);
            apply(ed, "dash", ids, |n| {
                n.style.dash = match k {
                    0 => vec![],
                    1 => vec![sw * 4.0, sw * 3.0],
                    _ => vec![sw.min(2.0), sw * 2.5],
                };
                if k == 2 {
                    n.style.cap = Cap::Round;
                }
            });
        }
        let caps = [
            (Cap::Butt, "Butt"),
            (Cap::Round, "Round"),
            (Cap::Square, "Square"),
        ];
        if let Some(v) = combo(ui, "cap", s.cap, &caps, w) {
            apply(ed, "cap", ids, |n| n.style.cap = v);
        }
        let joins = [
            (Join::Miter, "Miter"),
            (Join::Round, "Round"),
            (Join::Bevel, "Bevel"),
        ];
        if let Some(v) = combo(ui, "join", s.join, &joins, w) {
            apply(ed, "join", ids, |n| n.style.join = v);
        }
    });
}

/// Appearance, as in Figma UI3: opacity and blend mode, then corner radius.
fn appearance(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    section_header(ui, "Appearance", |_| {});
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        let op = first.style.opacity * 100.0;
        let mode = NumMode {
            mixed: mixed(ed, ids, |n| n.style.opacity),
            ..Default::default()
        };
        if let Some(v) = num_input_with(ui, ed, "Opacity", "%", mode, op, 0.5, 0.0..=100.0, w) {
            apply(ed, "opacity", ids, |n| n.style.opacity = v / 100.0);
        }
        let opts: Vec<(BlendMode, &str)> = BlendMode::ALL.iter().map(|b| (*b, b.label())).collect();
        let blend_mixed = mixed(ed, ids, |n| n.style.blend);
        if let Some(v) = combo_mixed(ui, "blend", first.style.blend, &opts, w, blend_mixed) {
            apply(ed, "blend", ids, |n| n.style.blend = v);
        }
    });
    if !matches!(
        first.kind,
        NodeKind::Rect | NodeKind::Frame { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. }
    ) {
        return;
    }
    let corners_btn = matches!(first.kind, NodeKind::Rect | NodeKind::Frame { .. });
    let per_corner = first.style.radii.is_some();
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        ui.add_enabled_ui(!per_corner, |ui| {
            picker::field(ui, ed, ids, first, "borderRadius", w, |ui, ed| {
                let mode = NumMode {
                    mixed: mixed(ed, ids, |n| n.style.corner_radius),
                    ..Default::default()
                };
                if let Some(v) = num_field_with(
                    ui,
                    ed,
                    "Radius",
                    mode,
                    first.style.corner_radius,
                    0.5,
                    0.0..=1e4,
                    w,
                ) {
                    apply_unlinking(ed, "radius", ids, &["borderRadius"], |n| {
                        n.style.corner_radius = v
                    });
                }
            });
        });
        if corners_btn && icon_btn(ui, theme::Icon::Corners, per_corner, "Independent corners") {
            apply_unlinking(ed, "radius", ids, &["borderRadius"], |n| {
                n.style.radii = if n.style.radii.is_some() {
                    None
                } else {
                    Some([n.style.corner_radius; 4])
                }
            });
        }
    });
    if per_corner {
        let rr = first.style.corner_radii();
        grid_row(ui, |ui| {
            let w = cols(ui, 4);
            for (i, p) in ["TL", "TR", "BR", "BL"].iter().enumerate() {
                let mode = NumMode {
                    mixed: mixed(ed, ids, |n| n.style.corner_radii()[i]),
                    ..Default::default()
                };
                if let Some(v) = num_field_with(ui, ed, p, mode, rr[i], 0.5, 0.0..=1e4, w) {
                    apply_unlinking(ed, "radius", ids, &["borderRadius"], |n| {
                        let mut r = n.style.corner_radii();
                        r[i] = v;
                        n.style.radii = Some(r);
                    });
                }
            }
        });
    }
}

/// Per-side border widths for boxes: one toggle splits the weight into top, right, bottom
/// and left (CSS `border-*-width`).
fn border_widths(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let s = &first.style;
    let sides = s.stroke_sides;
    if let Some(sw) = sides {
        grid_row(ui, |ui| {
            let w = ((ui.available_width() - FIELD_H - GAP * 4.0) / 4.0).floor();
            for (i, p) in ["T", "R", "B", "L"].iter().enumerate() {
                let mode = NumMode {
                    mixed: mixed(ed, ids, |n| {
                        n.style.stroke_sides.map_or(n.style.stroke_width, |a| a[i])
                    }),
                    ..Default::default()
                };
                if let Some(v) = num_field_with(ui, ed, p, mode, sw[i], 0.1, 0.0..=500.0, w) {
                    apply(ed, "stroke width", ids, |n| {
                        let mut a = n.style.stroke_sides.unwrap_or([n.style.stroke_width; 4]);
                        a[i] = v;
                        n.style.stroke_sides = Some(a);
                    });
                }
            }
            if icon_btn(ui, theme::Icon::Corners, true, "Same width on every side") {
                apply(ed, "stroke width", ids, |n| {
                    if let Some(a) = n.style.stroke_sides.take() {
                        n.style.stroke_width = a.iter().copied().fold(0.0, f64::max);
                    }
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            caption(ui, "Width per side");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_btn(ui, theme::Icon::Corners, false, "Set each side's width") {
                    apply(ed, "stroke width", ids, |n| {
                        n.style.stroke_sides = Some([n.style.stroke_width; 4]);
                        n.style.stroke_align = StrokeAlign::Inside;
                    });
                }
            });
        });
    }
}

/// The eye toggle that hides a row without removing it, as in Paper.
pub(super) fn visibility(ui: &mut Ui, visible: bool) -> bool {
    let icon = if visible {
        theme::Icon::Eye
    } else {
        theme::Icon::EyeSlash
    };
    theme::icon_button(ui, icon, FIELD_H, false)
        .on_hover_text(if visible { "Hide" } else { "Show" })
        .clicked()
}

const LINE_STYLES: [(LineStyle, &str); 3] = [
    (LineStyle::Solid, "Solid"),
    (LineStyle::Dashed, "Dashed"),
    (LineStyle::Dotted, "Dotted"),
];

/// CSS outline: a line outside the box that takes no layout space.
fn outline_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let o = first.style.outline;
    let set = |ed: &mut Editor, f: &dyn Fn(&mut Outline)| {
        apply(ed, "outline", ids, |n| {
            if let Some(o) = &mut n.style.outline {
                f(o);
                // Editing a hidden outline shows it again.
                o.visible = true;
            }
        });
    };
    let mut add = false;
    let mut remove = false;
    let title = section_header_add(ui, "Outline", o.is_none(), |ui| {
        if o.is_some() {
            remove = add_remove(ui, false, "Remove outline");
        } else {
            add = add_remove(ui, true, "Add outline");
        }
    });
    if remove {
        apply(ed, "outline", ids, |n| n.style.outline = None);
    } else if add || title {
        apply(ed, "outline", ids, |n| {
            n.style.outline = Some(Outline::default())
        });
    }
    let Some(o) = o else { return };
    if mixed(ed, ids, |n| n.style.outline) {
        if replace_mixed(ui, "outlines") {
            apply(ed, "outline", ids, |n| n.style.outline = Some(o));
        }
        return;
    }
    grid_row(ui, |ui| {
        let w = ui.available_width() - FIELD_H - GAP;
        if let Some(c) = color_chip(ui, ed, o.color, w, None).color {
            set(ed, &|o| o.color = c);
        }
        if visibility(ui, o.visible) {
            apply(ed, "outline", ids, |n| {
                if let Some(o) = &mut n.style.outline {
                    o.visible = !o.visible;
                }
            });
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(v) = num_field(ui, ed, "Width", o.width, 0.1, 0.0..=500.0, w) {
            set(ed, &|o| o.width = v);
        }
        if let Some(v) = num_field(ui, ed, "Offset", o.offset, 0.1, -500.0..=500.0, w) {
            set(ed, &|o| o.offset = v);
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(v) = combo(ui, "outline-style", o.style, &LINE_STYLES, w) {
            set(ed, &|o| o.style = v);
        }
    });
}

/// Shadow (outer) or Inner shadow: CSS `box-shadow` entries, listed top first.
fn shadow_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node, inset: bool) {
    let (title, noun) = if inset {
        ("Inner shadow", "inner shadow")
    } else {
        ("Shadow", "shadow")
    };
    let empty = !first.style.shadows.iter().any(|s| s.inset == inset);
    let mut add = false;
    let title_clicked = section_header_add(ui, title, empty, |ui| {
        add = add_remove(ui, true, &format!("Add {noun}"));
    });
    if add || title_clicked {
        apply(ed, "shadows", ids, |n| {
            let s = if inset {
                Shadow {
                    inset: true,
                    y: 2.0,
                    blur: 4.0,
                    ..Shadow::default()
                }
            } else {
                Shadow::default()
            };
            // New entries go on top, like a new fill.
            n.style.shadows.insert(0, s);
        });
    }
    let list: Vec<(usize, Shadow)> = first
        .style
        .shadows
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, s)| s.inset == inset)
        .collect();
    let of_kind = |n: &Node| -> Vec<Shadow> {
        n.style
            .shadows
            .iter()
            .copied()
            .filter(|s| s.inset == inset)
            .collect()
    };
    if mixed(ed, ids, of_kind) {
        if replace_mixed(ui, &format!("{noun}s")) {
            let mine: Vec<Shadow> = list.iter().map(|(_, s)| *s).collect();
            apply(ed, "shadows", ids, |n| {
                n.style.shadows.retain(|s| s.inset != inset);
                n.style.shadows.extend(mine.iter().copied());
            });
        }
        return;
    }
    let scope = if inset { "shadows-inner" } else { "shadows" };
    let many = list.len() > 1;
    let mut moved = None;
    for (i, sh) in list {
        ui.push_id(("shadow", inset, i), |ui| {
            reorder::row(ui, scope, i, (i, i + 1), many, &mut moved, |ui, grip| {
                shadow_row(ui, ed, ids, i, &sh, noun, grip)
            })
        });
    }
    if let Some((from, slot)) = moved {
        apply(ed, "shadows", ids, |n| {
            reorder::move_to_slot(&mut n.style.shadows, from, slot)
        });
        ed.history.seal();
    }
}

fn shadow_row(
    ui: &mut Ui,
    ed: &mut Editor,
    ids: &[NodeId],
    i: usize,
    sh: &Shadow,
    noun: &str,
    grip: &reorder::Grip,
) {
    let set = |ed: &mut Editor, f: &dyn Fn(&mut Shadow)| {
        apply(ed, "shadows", ids, |n| {
            if let Some(s) = n.style.shadows.get_mut(i) {
                f(s);
                s.visible = true;
            }
        });
    };
    grid_row(ui, |ui| {
        grip.show(ui);
        let w = ui.available_width() - (FIELD_H + GAP) * 2.0;
        if let Some(c) = color_chip(ui, ed, sh.color, w, None).color {
            set(ed, &|s| s.color = c);
        }
        if visibility(ui, sh.visible) {
            apply(ed, "shadows", ids, |n| {
                if let Some(s) = n.style.shadows.get_mut(i) {
                    s.visible = !s.visible;
                }
            });
        }
        if add_remove(ui, false, &format!("Remove {noun}")) {
            apply(ed, "shadows", ids, |n| {
                if i < n.style.shadows.len() {
                    n.style.shadows.remove(i);
                }
            });
        }
    });
    effects::shadow_mode_row(ui, ed, ids, i, sh);
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(v) = num_field(ui, ed, "X", sh.x, 0.5, -1e4..=1e4, w) {
            set(ed, &|s| s.x = v);
        }
        if let Some(v) = num_field(ui, ed, "Y", sh.y, 0.5, -1e4..=1e4, w) {
            set(ed, &|s| s.y = v);
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(v) = num_field(ui, ed, "Blur", sh.blur, 0.5, 0.0..=250.0, w) {
            set(ed, &|s| s.blur = v);
        }
        // Drop shadows have no spread.
        if !sh.drop
            && let Some(v) = num_field(ui, ed, "Spread", sh.spread, 0.5, -250.0..=250.0, w)
        {
            set(ed, &|s| s.spread = v);
        }
    });
}
