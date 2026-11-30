//! Style panel behavior driven headlessly through egui events: "Mixed" values, line height
//! "Auto", hex entry, drag-to-reorder, and light/dark captures of the panel
//! (saved under `.artifacts/style-polish/`, ignored by git).

mod common;

use common::gpu;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect as ERect, vec2};
use sketch_rs::editor::Editor;
use sketch_rs::geom::Rect;
use sketch_rs::model::{
    AutoLayout, Color, Document, Node, NodeId, NodeKind, Paint, Shadow, TextAlign,
};
use sketch_rs::ui::UiState;
use sketch_rs::ui::inspector::{self, reorder};

const W: f32 = 320.0;
const H: f32 = 1500.0;

struct Panel {
    ctx: egui::Context,
    ed: Editor,
    st: UiState,
    t: f64,
    /// Every texture upload so far, for the capture's renderer.
    uploads: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
}

impl Panel {
    fn new(ed: Editor) -> Panel {
        let ctx = egui::Context::default();
        sketch_rs::ui::setup_style(&ctx);
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        Panel {
            ctx,
            ed,
            st: UiState::default(),
            t: 0.0,
            uploads: vec![],
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.t += 0.05;
        let raw = egui::RawInput {
            screen_rect: Some(ERect::from_min_size(Pos2::ZERO, vec2(W, H))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let (ed, st) = (&mut self.ed, &mut self.st);
        let mut out = self.ctx.run_ui(raw, |ui| {
            let bg = sketch_rs::theme::pal(ui).inspector;
            ui.painter().rect_filled(ui.max_rect(), 0.0, bg);
            inspector::panel(ui, ed, st);
        });
        for (id, deltas) in out.textures_delta.set.drain() {
            self.uploads.extend(deltas.into_iter().map(|d| (id, d)));
        }
        out.textures_delta.clear();
        out
    }

    /// Settle layout and focus.
    fn settle(&mut self) -> egui::FullOutput {
        self.frame(vec![]);
        self.frame(vec![])
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
    }

    /// Select all in the focused field, type `text`, press Enter.
    fn type_and_enter(&mut self, text: &str) {
        let key = |k, pressed, m| Event::Key {
            key: k,
            physical_key: Some(k),
            pressed,
            repeat: false,
            modifiers: m,
        };
        self.frame(vec![
            key(egui::Key::A, true, Modifiers::COMMAND),
            key(egui::Key::A, false, Modifiers::COMMAND),
        ]);
        self.frame(vec![Event::Text(text.into())]);
        self.frame(vec![key(egui::Key::Enter, true, Modifiers::NONE)]);
        self.frame(vec![key(egui::Key::Enter, false, Modifiers::NONE)]);
        self.settle();
    }
}

/// Positions of every painted text equal to `s`.
fn texts(out: &egui::FullOutput, s: &str) -> Vec<Pos2> {
    fn walk(shape: &egui::epaint::Shape, s: &str, found: &mut Vec<Pos2>) {
        match shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == s => {
                found.push(t.pos + t.galley.size() * 0.5)
            }
            egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| walk(x, s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    for c in &out.shapes {
        walk(&c.shape, s, &mut found);
    }
    found
}

fn all_texts(out: &egui::FullOutput) -> Vec<(String, Pos2)> {
    fn walk(shape: &egui::epaint::Shape, found: &mut Vec<(String, Pos2)>) {
        match shape {
            egui::epaint::Shape::Text(t) => found.push((t.galley.text().to_string(), t.pos)),
            egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| walk(x, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    for c in &out.shapes {
        walk(&c.shape, &mut found);
    }
    found
}

fn doc_with(nodes: Vec<Node>) -> (Editor, Vec<NodeId>) {
    let mut ed = Editor::new(Document::default());
    let ids: Vec<NodeId> = nodes.into_iter().map(|n| ed.add_node(n, None)).collect();
    ed.select(ids.clone());
    (ed, ids)
}

fn rect(radius: f64) -> Node {
    let mut n = Node::new(NodeId(0), NodeKind::Rect, Rect::new(0.0, 0.0, 80.0, 60.0));
    n.style.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0x99))];
    n.style.corner_radius = radius;
    n
}

fn text_node() -> Node {
    Node::new(
        NodeId(0),
        NodeKind::Text {
            text: "Hello".into(),
            font_size: 16.0,
            auto_width: true,
            align: TextAlign::Left,
        },
        Rect::new(0.0, 0.0, 80.0, 20.0),
    )
}

#[test]
fn mixed_radius_shows_mixed_and_typing_sets_every_layer() {
    let (ed, ids) = doc_with(vec![rect(4.0), rect(8.0)]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let mixed = texts(&out, "Mixed");
    assert_eq!(mixed.len(), 1, "only the radius differs");
    let radius = texts(&out, "Radius")[0];
    assert!(
        (mixed[0].y - radius.y).abs() < 6.0,
        "{mixed:?} vs {radius:?}: {:?}",
        all_texts(&out)
    );

    p.click(mixed[0]);
    p.type_and_enter("6");
    for id in &ids {
        assert_eq!(p.ed.doc.get(*id).unwrap().style.corner_radius, 6.0);
    }
    assert!(texts(&p.settle(), "Mixed").is_empty());
}

#[test]
fn equal_radii_do_not_show_mixed() {
    let (ed, _) = doc_with(vec![rect(4.0), rect(4.0)]);
    let mut p = Panel::new(ed);
    assert!(texts(&p.settle(), "Mixed").is_empty());
}

#[test]
fn mixed_fill_lists_offer_to_replace_them_with_the_first_layers() {
    let mut b = rect(0.0);
    b.style.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
    let (ed, ids) = doc_with(vec![rect(0.0), b]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let btn = texts(&out, "Click to replace mixed fills");
    assert_eq!(btn.len(), 1);
    p.click(btn[0]);
    p.settle();
    let want = vec![Paint::solid(Color::rgb(0x33, 0x66, 0x99))];
    for id in &ids {
        assert_eq!(p.ed.doc.get(*id).unwrap().style.fills, want);
    }
    assert!(texts(&p.settle(), "Click to replace mixed fills").is_empty());
}

#[test]
fn mixed_shadow_lists_offer_to_replace_them() {
    let mut a = rect(0.0);
    a.style.shadows = vec![Shadow::default()];
    let (ed, ids) = doc_with(vec![a, rect(0.0)]);
    let mut p = Panel::new(ed);
    let btn = texts(&p.settle(), "Click to replace mixed shadows");
    assert_eq!(btn.len(), 1);
    p.click(btn[0]);
    p.settle();
    for id in &ids {
        assert_eq!(p.ed.doc.get(*id).unwrap().style.shadows.len(), 1);
    }
}

#[test]
fn hex_field_takes_typed_text_and_enter() {
    let (ed, ids) = doc_with(vec![rect(0.0)]);
    let mut p = Panel::new(ed);
    let hex = texts(&p.settle(), "336699");
    assert!(!hex.is_empty(), "the fill's hex is shown");
    p.click(hex[0]);
    p.type_and_enter("2B7FFF");
    let n = p.ed.doc.get(ids[0]).unwrap();
    assert_eq!(n.style.fill().unwrap().to_hex().to_lowercase(), "#2b7fff");
    assert_eq!(n.style.fills.len(), 1);
}

#[test]
fn line_height_zero_reads_auto_and_auto_sets_zero() {
    let (ed, ids) = doc_with(vec![text_node()]);
    let mut p = Panel::new(ed);
    let auto = texts(&p.settle(), "Auto");
    assert_eq!(auto.len(), 1, "line height 0 reads Auto");
    p.click(auto[0]);
    p.type_and_enter("150");
    assert_eq!(
        p.ed.doc.get(ids[0]).unwrap().text_style.line_height,
        Some(1.5)
    );
    let out = p.settle();
    let shown = texts(&out, "150");
    if shown.is_empty() {
        eprintln!("TEXTS {:?}", all_texts(&out));
    }
    assert_eq!(shown.len(), 1, "now shows 150 (and % beside it)");
    p.click(shown[0]);
    p.type_and_enter("auto");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().text_style.line_height, None);
    assert_eq!(texts(&p.settle(), "Auto").len(), 1);
}

/// Drag the grip of `from` to the lower half of the row of grip `to`.
fn drag_grip(p: &mut Panel, scope: &str, from: usize, to: usize, drop_dy: f32) {
    let center = |p: &Panel, i: usize| {
        p.ctx
            .read_response(reorder::grip_id(scope, i))
            .expect("grip drawn")
            .rect
            .center()
    };
    let (a, b) = (center(p, from), center(p, to));
    let target = b + vec2(60.0, drop_dy);
    p.frame(vec![Event::PointerMoved(a)]);
    p.frame(vec![Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let steps = 6;
    for s in 1..=steps {
        let q = a + (target - a) * (s as f32 / steps as f32);
        p.frame(vec![Event::PointerMoved(q)]);
    }
    p.frame(vec![Event::PointerMoved(target)]);
    p.frame(vec![Event::PointerButton {
        pos: target,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    p.settle();
}

#[test]
fn dragging_a_fill_grip_reorders_the_fills() {
    let mut n = rect(0.0);
    let (r, g, b) = (
        Color::rgb(255, 0, 0),
        Color::rgb(0, 255, 0),
        Color::rgb(0, 0, 255),
    );
    n.style.fills = vec![Paint::solid(r), Paint::solid(g), Paint::solid(b)];
    let (ed, ids) = doc_with(vec![n]);
    let mut p = Panel::new(ed);
    p.settle();
    let fills = |p: &Panel| p.ed.doc.get(ids[0]).unwrap().style.fills.clone();
    // Rows show the top fill first: blue's row is the top one. Drop red on its upper half:
    // red becomes the top fill.
    drag_grip(&mut p, "fills", 0, 2, -9.0);
    assert_eq!(
        fills(&p),
        vec![Paint::solid(g), Paint::solid(b), Paint::solid(r)]
    );
    // Drop the top fill (red, now index 2) on the lower half of the bottom row (green):
    // red goes underneath green.
    drag_grip(&mut p, "fills", 2, 0, 9.0);
    assert_eq!(
        fills(&p),
        vec![Paint::solid(r), Paint::solid(g), Paint::solid(b)]
    );
    // One undo per drop.
    p.ed.undo();
    assert_eq!(
        fills(&p),
        vec![Paint::solid(g), Paint::solid(b), Paint::solid(r)]
    );
}

#[test]
fn dragging_a_shadow_grip_reorders_the_shadows() {
    let sh = |x: f64| Shadow {
        x,
        ..Shadow::default()
    };
    let mut n = rect(0.0);
    n.style.shadows = vec![sh(1.0), sh(2.0), sh(3.0)];
    let (ed, ids) = doc_with(vec![n]);
    let mut p = Panel::new(ed);
    p.settle();
    // A shadow row has three lines; its lower half starts about 40px below the grip.
    drag_grip(&mut p, "shadows", 0, 2, 60.0);
    let xs: Vec<f64> =
        p.ed.doc
            .get(ids[0])
            .unwrap()
            .style
            .shadows
            .iter()
            .map(|s| s.x)
            .collect();
    assert_eq!(xs, vec![2.0, 3.0, 1.0]);
}

/// A frame that exercises every kind of control in the panel.
fn showcase() -> Editor {
    let mut n = Node::new(
        NodeId(0),
        NodeKind::Frame { clip: false },
        Rect::new(0.0, 0.0, 240.0, 160.0),
    );
    n.style.fills = vec![
        Paint::solid(Color::rgb(0x2b, 0x7f, 0xff)),
        Paint::solid(Color::rgba(0xff, 0xff, 0xff, 128)),
    ];
    n.style.stroke = Some(Color::rgb(0x20, 0x20, 0x20));
    n.style.corner_radius = 12.0;
    n.style.shadows = vec![
        Shadow {
            y: 4.0,
            blur: 12.0,
            ..Shadow::default()
        },
        Shadow {
            inset: true,
            y: 2.0,
            blur: 4.0,
            ..Shadow::default()
        },
    ];
    n.layout = Some(AutoLayout::default());
    doc_with(vec![n]).0
}

fn capture(g: &sketch_rs::render::gpu::Headless, p: &mut Panel, light: bool) -> image::RgbaImage {
    p.ctx.set_theme(if light {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
    p.settle();
    let out = p.settle();
    let ppp = out.pixels_per_point;
    let size = [(W * ppp) as u32, (H * ppp) as u32];
    let mut r = egui_wgpu::Renderer::new(
        &g.device,
        sketch_rs::render::gpu::OFFSCREEN_FORMAT,
        egui_wgpu::RendererOptions::default(),
    );
    for (id, d) in &p.uploads {
        r.update_texture(&g.device, &g.queue, *id, d);
    }
    let prims = p.ctx.tessellate(out.shapes, ppp);
    let sd = egui_wgpu::ScreenDescriptor {
        size_in_pixels: size,
        pixels_per_point: ppp,
    };
    let tex = g.target(size);
    let view = tex.create_view(&Default::default());
    let mut enc = g.device.create_command_encoder(&Default::default());
    let extra = r.update_buffers(&g.device, &g.queue, &mut enc, &prims, &sd);
    {
        let mut pass = enc
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("panel"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        r.render(&mut pass, &prims, &sd);
    }
    g.queue.submit(extra.into_iter().chain([enc.finish()]));
    g.read(&tex)
}

#[test]
fn light_and_dark_captures_of_the_style_panel() {
    let Some(g) = gpu() else { return };
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".artifacts/style-polish");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, light) in [
        ("style-panel-dark.png", false),
        ("style-panel-light.png", true),
    ] {
        let mut p = Panel::new(showcase());
        let img = capture(g, &mut p, light);
        img.save(dir.join(name)).unwrap();
        // The panel background follows the theme.
        let bg = img.get_pixel(2, 2).0;
        let lum = bg[0] as u32 + bg[1] as u32 + bg[2] as u32;
        assert_eq!(lum > 384, light, "{name}: background {bg:?}");
    }
}

#[test]
fn picking_drop_shadow_in_the_mode_menu_sets_drop_and_clears_spread() {
    use sketch_rs::model::ShadowMode;
    let mut a = rect(0.0);
    a.style.shadows = vec![Shadow {
        spread: 6.0,
        ..Shadow::default()
    }];
    let (ed, ids) = doc_with(vec![a]);
    let mut p = Panel::new(ed);
    let menu = texts(&p.settle(), "Box shadow");
    assert_eq!(menu.len(), 1, "the mode menu shows the current mode");
    p.click(menu[0]);
    let drop = texts(&p.settle(), "Drop shadow");
    assert_eq!(drop.len(), 1, "the open menu lists Drop shadow");
    p.click(drop[0]);
    let out = p.settle();
    let n = p.ed.doc.get(ids[0]).unwrap();
    assert_eq!(n.style.shadow_mode, ShadowMode::Drop);
    assert_eq!(
        n.style.shadows[0].spread, 0.0,
        "drop shadows have no spread"
    );
    assert_eq!(
        texts(&out, "Drop shadow").len(),
        1,
        "the menu now reads Drop shadow"
    );
}

#[test]
fn adding_a_filter_and_picking_invert_from_its_menu() {
    use sketch_rs::model::FilterKind;
    let (ed, ids) = doc_with(vec![rect(0.0)]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let header = texts(&out, "Filters");
    assert_eq!(header.len(), 1);
    // The header's "+" is the last control on the header row, at the panel's right edge.
    let plus = (0..60)
        .map(|i| Pos2::new(W - 4.0 - i as f32, header[0].y))
        .find(|pos| {
            let mut probe = Panel::new(doc_with(vec![rect(0.0)]).0);
            probe.settle();
            probe.click(*pos);
            probe.settle();
            probe
                .ed
                .doc
                .get(probe.ed.selection[0])
                .unwrap()
                .style
                .filters
                .len()
                == 1
        })
        .expect("a + button on the Filters header");
    p.click(plus);
    let out = p.settle();
    let n = p.ed.doc.get(ids[0]).unwrap();
    assert_eq!(
        n.style.filters.len(),
        1,
        "clicking the empty section adds a filter"
    );
    assert_eq!(n.style.filters[0].kind, FilterKind::Blur);
    let blur = texts(&out, "Blur");
    assert!(!blur.is_empty());
    p.click(*blur.last().unwrap());
    let invert = texts(&p.settle(), "Invert");
    assert_eq!(invert.len(), 1, "the open menu lists Invert");
    p.click(invert[0]);
    p.settle();
    let f = &p.ed.doc.get(ids[0]).unwrap().style.filters[0];
    assert_eq!(f.kind, FilterKind::Invert);
    assert_eq!(f.value, 100.0, "switching type takes that type's default");
}

/// A click on a section's title, found by its painted text.
fn click_title(p: &mut Panel, title: &str) {
    let out = p.settle();
    let at = *texts(&out, title)
        .first()
        .unwrap_or_else(|| panic!("no {title} title: {:?}", all_texts(&out)));
    p.click(at);
    p.settle();
}

#[test]
fn clicking_the_empty_filters_title_adds_one_blur_and_only_once() {
    let (ed, ids) = doc_with(vec![rect(0.0)]);
    let mut p = Panel::new(ed);
    click_title(&mut p, "Filters");
    let f = p.ed.doc.get(ids[0]).unwrap().style.filters.clone();
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0], sketch_rs::model::Filter::default());
    click_title(&mut p, "Filters");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().style.filters.len(), 1);
}

#[test]
fn clicking_the_empty_shadow_title_adds_one_shadow_and_only_once() {
    let (ed, ids) = doc_with(vec![rect(0.0)]);
    let mut p = Panel::new(ed);
    click_title(&mut p, "Shadow");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().style.shadows.len(), 1);
    click_title(&mut p, "Shadow");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().style.shadows.len(), 1);
}

#[test]
fn clicking_the_empty_fill_title_adds_one_fill_and_only_once() {
    let mut n = rect(0.0);
    n.style.fills.clear();
    let (ed, ids) = doc_with(vec![n]);
    let mut p = Panel::new(ed);
    click_title(&mut p, "Fill");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().style.fills.len(), 1);
    click_title(&mut p, "Fill");
    assert_eq!(p.ed.doc.get(ids[0]).unwrap().style.fills.len(), 1);
}

fn text_of_size(size: f64) -> Node {
    let mut n = text_node();
    if let NodeKind::Text { font_size, .. } = &mut n.kind {
        *font_size = size;
    }
    n
}

#[test]
fn mixed_font_size_shows_mixed_and_typing_sets_every_text() {
    let (ed, ids) = doc_with(vec![text_of_size(12.0), text_of_size(16.0)]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let mixed = texts(&out, "Mixed");
    let size = texts(&out, "Size")[0];
    let at = mixed
        .iter()
        .find(|m| (m.y - size.y).abs() < 6.0)
        .unwrap_or_else(|| panic!("{mixed:?} vs {size:?}"));
    p.click(*at);
    p.type_and_enter("20");
    for id in &ids {
        let n = p.ed.doc.get(*id).unwrap();
        assert_eq!(n.kind.font_size(), Some(20.0));
    }
}

#[test]
fn mixed_text_colors_show_a_mixed_color_field() {
    let mut a = text_node();
    a.style.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
    let mut b = text_node();
    b.style.fills = vec![Paint::solid(Color::rgb(0, 0, 255))];
    let (ed, _) = doc_with(vec![a, b]);
    let mut p = Panel::new(ed);
    // The hex field is empty with a "Mixed" hint, so no hex text shows.
    let out = p.settle();
    assert!(texts(&out, "FF0000").is_empty() && texts(&out, "0000FF").is_empty());
    assert!(!texts(&out, "Mixed").is_empty());
}

#[test]
fn mixed_independent_corner_radius_shows_mixed_and_typing_sets_every_layer() {
    let mut a = rect(0.0);
    a.style.radii = Some([4.0; 4]);
    let mut b = rect(0.0);
    b.style.radii = Some([8.0; 4]);
    let (ed, ids) = doc_with(vec![a, b]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let tl = texts(&out, "TL")[0];
    let at = *texts(&out, "Mixed")
        .iter()
        .find(|m| (m.y - tl.y).abs() < 6.0)
        .unwrap_or_else(|| panic!("{:?}", all_texts(&out)));
    p.click(at);
    p.type_and_enter("6");
    for id in &ids {
        assert_eq!(
            p.ed.doc.get(*id).unwrap().style.corner_radii()[0],
            6.0,
            "top-left corner"
        );
    }
}

#[test]
fn mixed_side_border_widths_show_mixed() {
    let mk = |w: f64| {
        let mut n = rect(0.0);
        n.style.stroke = Some(Color::INK);
        n.style.stroke_sides = Some([w, 1.0, 1.0, 1.0]);
        n
    };
    let (ed, ids) = doc_with(vec![mk(2.0), mk(5.0)]);
    let mut p = Panel::new(ed);
    let out = p.settle();
    let t = texts(&out, "T")[0];
    let at = *texts(&out, "Mixed")
        .iter()
        .find(|m| (m.y - t.y).abs() < 6.0)
        .unwrap_or_else(|| panic!("{:?}", all_texts(&out)));
    p.click(at);
    p.type_and_enter("3");
    for id in &ids {
        assert_eq!(
            p.ed.doc.get(*id).unwrap().style.stroke_sides.unwrap()[0],
            3.0
        );
    }
}
