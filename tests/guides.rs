//! Layout guides draw on the interactive canvas only, clipped to their frame.

mod common;

use common::{editor, ev_drag, gpu, key, px, render_canvas};
use sketch_rs::editor::{Key, Modifiers};
use sketch_rs::geom::{Rect, v2};
use sketch_rs::io::{png, svg};
use sketch_rs::model::{Color, Guide, GuideAlign, GuideKind, Node, NodeKind, Paint};

fn columns() -> Guide {
    Guide {
        kind: GuideKind::Columns,
        count: 4,
        gap: 20.0,
        margin: 0.0,
        align: GuideAlign::Stretch,
        color: Color::rgba(255, 0, 0, 255),
        ..Guide::default()
    }
}

/// A 200x100 white frame at (50, 50) with one opaque red column guide set.
fn setup() -> sketch_rs::editor::Editor {
    let mut e = editor(400.0, 300.0);
    let id = e.doc.alloc_id();
    let mut n = Node::new(
        id,
        NodeKind::Frame { clip: true },
        Rect::new(50.0, 50.0, 200.0, 100.0),
    );
    n.style.fills = vec![Paint::solid(Color::WHITE)];
    n.style.guides = vec![columns()];
    e.doc.nodes.insert(id, n);
    e.doc.root.push(id);
    e
}

fn chord() -> Modifiers {
    Modifiers {
        shift: true,
        alt: true,
        ..Modifiers::cmd()
    }
}

fn is_red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 60 && p[2] < 60
}

#[test]
fn guides_show_on_the_canvas_clipped_to_the_frame_and_toggle() {
    let Some(g) = gpu() else { return };
    let mut e = setup();
    let img = render_canvas(g, &e);
    // 4 tracks of (200 - 3*20)/4 = 35: the first spans x 50..85.
    assert!(is_red(px(&img, v2(60.0, 100.0))), "inside a track");
    assert!(!is_red(px(&img, v2(95.0, 100.0))), "inside a gap");
    assert!(
        !is_red(px(&img, v2(60.0, 40.0))),
        "above the frame is clipped"
    );
    assert!(
        !is_red(px(&img, v2(60.0, 160.0))),
        "below the frame is clipped"
    );

    key(&mut e, Key::Char('g'), chord());
    assert!(!e.show_guides, "the shortcut hides guides");
    let img = render_canvas(g, &e);
    assert!(!is_red(px(&img, v2(60.0, 100.0))));
    key(&mut e, Key::Char('g'), chord());
    assert!(e.show_guides);
}

#[test]
fn guides_are_not_exported() {
    let Some(g) = gpu() else { return };
    let e = setup();
    let img = png::render(g, &e.doc, None, 1.0, Some(Color::WHITE)).unwrap();
    assert!(
        img.pixels().all(|p| !is_red(p.0)),
        "PNG export has no guide pixels"
    );
    let s = svg::export(&e.doc, None, Some(Color::WHITE)).unwrap();
    assert!(!s.contains("#ff0000") && !s.contains("rgb(255,0,0)"));
}

#[test]
fn hidden_guides_are_not_drawn() {
    let Some(g) = gpu() else { return };
    let mut e = setup();
    let id = e.doc.root[0];
    e.doc.nodes.get_mut(&id).unwrap().style.guides[0].visible = false;
    let img = render_canvas(g, &e);
    assert!(!is_red(px(&img, v2(60.0, 100.0))));
}

// ------------------------------------------------------------------------------ FX4

use sketch_rs::editor::Editor;
use sketch_rs::model::NodeId;
use sketch_rs::render::guides::{guide_quads, snap_lines};

/// The frame from `setup` plus a 14x14 rect whose left edge sits at world x = 80.
fn with_child() -> (Editor, NodeId, NodeId) {
    let mut e = setup();
    let frame = e.doc.root[0];
    let id = e.doc.alloc_id();
    let mut n = Node::new(id, NodeKind::Rect, Rect::new(30.0, 20.0, 14.0, 14.0));
    n.parent = Some(frame);
    n.style.fills = vec![Paint::solid(Color::rgba(0, 0, 255, 255))];
    e.doc.nodes.insert(id, n);
    e.doc.nodes.get_mut(&frame).unwrap().children.push(id);
    (e, frame, id)
}

/// Drag the child 7px right: its left edge ends 2px past the first column's right edge (85).
fn drag_child(e: &mut Editor, id: NodeId) -> f64 {
    e.selection = vec![id];
    ev_drag(e, v2(87.0, 77.0), v2(94.0, 77.0), 0.0, true);
    e.doc.world_rect(id).unwrap().x
}

#[test]
fn rotated_frame_guide_runs_along_the_rotated_axis() {
    let g = columns();
    let wr = Rect::new(50.0, 50.0, 200.0, 100.0);
    let angle = std::f64::consts::FRAC_PI_4;
    let quads = guide_quads(&g, &wr, angle, 1.0);
    assert_eq!(quads.len(), 4);
    // The first column's left edge: top-left to bottom-left corner of the first quad.
    let edge = quads[0][3] - quads[0][0];
    assert!((edge.len() - 100.0).abs() < 1e-9, "edge keeps its length");
    // A vertical edge turned by 45 degrees points down-left at 45 degrees.
    assert!((edge.x + edge.y).abs() < 1e-9 && edge.y > 0.0, "{edge:?}");
    // Rotation is about the frame center, so the quad is not where the upright one is.
    let upright = guide_quads(&g, &wr, 0.0, 1.0);
    assert!((upright[0][0].x - 50.0).abs() < 1e-9 && (upright[0][3].x - 50.0).abs() < 1e-9);
    assert!((quads[0][0] - upright[0][0]).len() > 1.0);
}

#[test]
fn guide_snap_lines_are_track_edges_and_grid_lines() {
    let wr = Rect::new(50.0, 50.0, 200.0, 100.0);
    let (xs, ys) = snap_lines(&columns(), &wr);
    assert!(ys.is_empty());
    assert_eq!(xs.len(), 8);
    assert!((xs[0] - 50.0).abs() < 1e-9 && (xs[1] - 85.0).abs() < 1e-9);
    let grid = Guide {
        kind: GuideKind::Grid,
        size: 25.0,
        ..Guide::default()
    };
    let (xs, ys) = snap_lines(&grid, &wr);
    assert_eq!((xs.len(), ys.len()), (9, 5));
    assert!((ys[1] - 75.0).abs() < 1e-9);
}

#[test]
fn dragging_a_layer_snaps_to_a_visible_column_edge() {
    let (mut e, _, id) = with_child();
    let x = drag_child(&mut e, id);
    assert_eq!(x, 85.0, "2px off the column edge lands on it");
}

#[test]
fn hidden_guides_do_not_snap() {
    let (mut e, frame, id) = with_child();
    e.doc.nodes.get_mut(&frame).unwrap().style.guides[0].visible = false;
    assert_eq!(drag_child(&mut e, id), 87.0);
}

#[test]
fn guides_hidden_with_the_shortcut_do_not_snap() {
    let (mut e, _, id) = with_child();
    e.show_guides = false;
    assert_eq!(drag_child(&mut e, id), 87.0);
}

#[test]
fn another_frames_guides_do_not_snap() {
    let (mut e, frame, id) = with_child();
    // Move the guide to a second, separate frame and leave the child's frame bare.
    let guides = std::mem::take(&mut e.doc.nodes.get_mut(&frame).unwrap().style.guides);
    let other = e.doc.alloc_id();
    let mut n = Node::new(
        other,
        NodeKind::Frame { clip: true },
        Rect::new(300.0, 50.0, 200.0, 100.0),
    );
    n.style.guides = guides;
    e.doc.nodes.insert(other, n);
    e.doc.root.push(other);
    assert_eq!(drag_child(&mut e, id), 87.0);
}

#[test]
fn resizing_a_layer_snaps_its_edge_to_a_guide() {
    let (mut e, _, id) = with_child();
    e.selection = vec![id];
    // Right edge at 94 world; drag its handle 9px right so it lands 2px short of 105.
    let h = v2(94.0, 77.0);
    ev_drag(&mut e, h, h + v2(9.0, 0.0), 0.0, true);
    let r = e.doc.world_rect(id).unwrap();
    assert_eq!(r.right(), 105.0, "{r:?}");
}
