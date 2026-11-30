//! Layout guides draw on the interactive canvas only, clipped to their frame.

mod common;

use common::{editor, gpu, key, px, render_canvas};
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
