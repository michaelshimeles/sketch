//! Design tokens: the MCP tools, `var()` in styles, layers following token changes, and
//! saving tokens with the project.

use serde_json::{Value, json};
use sketch_rs::mcp::{Out, exec};
use sketch_rs::model::{Color, NodeId, Paint};
use sketch_rs::project::{Manifest, Store};

fn store() -> Store {
    Store::open(std::env::temp_dir().join(format!("sketch-rs-tokens-{:016x}", fastrand::u64(..))))
        .unwrap()
}

fn host() -> exec::SessionHost {
    let mut h = exec::SessionHost::new(store());
    h.session.create(&mut h.ed, "Tokens test").unwrap();
    h
}

fn call(h: &mut exec::SessionHost, name: &str, args: Value) -> Value {
    match exec::call(h, name, &args) {
        Ok(outs) => match outs.into_iter().next() {
            Some(Out::Text(t)) => serde_json::from_str(&t).unwrap_or(Value::String(t)),
            _ => Value::Null,
        },
        Err(e) => panic!("{name} failed: {e}"),
    }
}

fn num(id: &Value) -> NodeId {
    NodeId(
        id.as_str()
            .unwrap()
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap(),
    )
}

fn fill(h: &exec::SessionHost, id: NodeId) -> Color {
    match h.ed.doc.get(id).unwrap().style.fills.last() {
        Some(Paint::Solid { color }) => *color,
        other => panic!("no solid fill: {other:?}"),
    }
}

fn hex(s: &str) -> Color {
    sketch_rs::mcp::css::color(s).unwrap()
}

/// Brand palette used by most tests.
fn palette(h: &mut exec::SessionHost) {
    let r = call(
        h,
        "create_tokens",
        json!({"tokens": [
            {"type": "color", "name": "--blue-500", "value": "#3b82f6"},
            {"type": "color", "name": "--primary", "value": "var(--blue-500)", "description": "Buttons and links"},
            {"type": "spacing", "name": "--space-2", "value": 8},
            {"type": "radius", "name": "--radius-md", "value": "6px"},
        ]}),
    );
    assert!(
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["result"] == "created"),
        "{r}"
    );
}

#[test]
fn create_and_list_tokens() {
    let mut h = host();
    palette(&mut h);

    // Bad entries fail on their own; good ones in the same call still land.
    let r = call(
        &mut h,
        "create_tokens",
        json!({"tokens": [
            {"type": "spacing", "name": "--bad", "value": "#fff"},
            {"type": "color", "name": "no-dashes", "value": "#fff"},
            {"type": "color", "name": "--loop", "value": "var(--loop)"},
            {"type": "color", "name": "--gray-100", "value": "#f3f4f6"},
        ]}),
    );
    let results: Vec<&str> = r["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["result"].as_str().unwrap())
        .collect();
    assert_eq!(results, ["error", "error", "error", "created"], "{r}");
    assert!(
        r["results"][2]["message"]
            .as_str()
            .unwrap()
            .contains("cycle")
    );

    let all = call(&mut h, "get_tokens", json!({}));
    assert_eq!(all["count"], 5, "{all}");
    let primary = &all["tokens"][1];
    assert_eq!(primary["name"], "--primary");
    assert_eq!(primary["value"], "var(--blue-500)");
    assert_eq!(primary["resolvedValue"], "#3b82f6");
    assert_eq!(primary["description"], "Buttons and links");
    assert_eq!(
        all["tokens"][2]["value"], "8px",
        "numbers become px for sizes"
    );

    let colors = call(&mut h, "get_tokens", json!({"types": ["color"]}));
    assert_eq!(colors["count"], 3);
    let five = call(&mut h, "get_tokens", json!({"namePattern": "*-500"}));
    assert_eq!(five["count"], 1);

    let css = call(&mut h, "get_tokens", json!({"format": "css"}));
    let css = css.as_str().unwrap();
    assert!(css.starts_with(":root {"), "{css}");
    assert!(css.contains("--space-2: 8px;"));
    let tw = call(&mut h, "get_tokens", json!({"format": "tailwind"}));
    let tw = tw.as_str().unwrap();
    assert!(
        tw.contains("--color-primary: var(--color-blue-500);"),
        "{tw}"
    );
    assert!(tw.contains("--spacing-2: 8px;"), "{tw}");

    let info = call(&mut h, "get_basic_info", json!({}));
    assert_eq!(info["tokens"].as_array().unwrap().len(), 5);
}

#[test]
fn layers_follow_token_changes() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "Card", "styles": {"width": "320px", "height": "200px", "padding": "var(--space-2)", "backgroundColor": "var(--primary)"}}),
    );
    let ab_id = num(&ab["id"]);
    let r = call(
        &mut h,
        "write_html",
        json!({
            "targetNodeId": ab["id"], "mode": "insert-children",
            "html": r#"<div layer-name="Button" style="width:120px; height:40px; background: var(--primary); border-radius: var(--radius-md)"></div>
                       <div layer-name="Plain" style="width:120px; height:40px; background: var(--primary)"></div>
                       <div layer-name="Fallback" style="width:40px; height:40px; background: var(--accent, #22c55e)"></div>"#,
        }),
    );
    let ids: Vec<NodeId> = r["createdNodeIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(num)
        .collect();
    let (button, plain, fallback) = (ids[0], ids[1], ids[2]);

    // Resolved on write, aliases followed, fallbacks used for unknown tokens.
    assert_eq!(fill(&h, ab_id), hex("#3b82f6"));
    assert_eq!(fill(&h, button), hex("#3b82f6"));
    assert_eq!(fill(&h, fallback), hex("#22c55e"));
    assert_eq!(
        h.ed.doc.get(ab_id).unwrap().layout.unwrap().padding,
        [8.0; 4]
    );
    assert_eq!(h.ed.doc.get(button).unwrap().style.corner_radius, 6.0);
    assert_eq!(h.ed.doc.get(button).unwrap().rect.x, 8.0);

    // Reads show the token reference.
    let cs = call(
        &mut h,
        "get_computed_styles",
        json!({"nodeIds": [ab["id"]]}),
    );
    let styles = cs.as_object().unwrap().values().next().unwrap();
    assert_eq!(styles["backgroundColor"], "var(--primary)", "{cs}");

    // A layer set by hand stops following the token.
    call(
        &mut h,
        "update_styles",
        json!({"updates": [{"nodeIds": [r["createdNodeIds"][1]], "styles": {"backgroundColor": "#000000"}}]}),
    );
    assert!(h.ed.doc.get(plain).unwrap().tokens.is_empty());

    // Changing a palette color reaches layers through the alias; spacing re-lays out.
    let r = call(
        &mut h,
        "set_tokens",
        json!({"tokens": [
            {"name": "--blue-500", "value": "#ef4444"},
            {"name": "--space-2", "value": "16px"},
        ]}),
    );
    assert_eq!(r["layersUpdated"], 2, "{r}");
    assert_eq!(fill(&h, ab_id), hex("#ef4444"));
    assert_eq!(fill(&h, button), hex("#ef4444"));
    assert_eq!(fill(&h, plain), hex("#000000"));
    assert_eq!(
        h.ed.doc.get(ab_id).unwrap().layout.unwrap().padding,
        [16.0; 4]
    );
    assert_eq!(h.ed.doc.get(button).unwrap().rect.x, 16.0);
    assert_eq!(h.ed.history.undo_labels().last(), Some("Update tokens"));

    // Rename: layers keep the link under the new name.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--primary", "newName": "--brand"}]}),
    );
    assert_eq!(
        h.ed.doc.get(button).unwrap().tokens["background"].raw,
        "var(--brand)"
    );
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--brand", "value": "#111827"}]}),
    );
    assert_eq!(fill(&h, button), hex("#111827"));

    // A fallback is replaced once the token exists.
    call(
        &mut h,
        "create_tokens",
        json!({"tokens": [{"type": "color", "name": "--accent", "value": "#a855f7"}]}),
    );
    assert_eq!(fill(&h, fallback), hex("#a855f7"));

    // Deleting a token keeps the last value and drops the link.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--brand", "delete": true}]}),
    );
    assert_eq!(fill(&h, button), hex("#111827"));
    assert!(
        !h.ed
            .doc
            .get(button)
            .unwrap()
            .tokens
            .contains_key("background")
    );
    h.ed.doc.validate().unwrap();
}

#[test]
fn a_property_edited_outside_the_tools_stops_following() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px", "backgroundColor": "var(--primary)"}}),
    );
    let id = num(&ab["id"]);
    // As the inspector would: change the fill directly.
    h.ed.edit("Fill", |tx| {
        tx.node_mut(id).unwrap().style.fills = vec![Paint::solid(hex("#facc15"))];
    });
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--blue-500", "value": "#ef4444"}]}),
    );
    assert_eq!(fill(&h, id), hex("#facc15"));
    assert!(h.ed.doc.get(id).unwrap().tokens.is_empty());
}

#[test]
fn unknown_tokens_are_reported_as_ignored_styles() {
    let mut h = host();
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px"}}),
    );
    let r = call(
        &mut h,
        "update_styles",
        json!({"updates": [{"nodeIds": [ab["id"]], "styles": {"backgroundColor": "var(--nope)"}}]}),
    );
    let ignored = r["ignoredStyles"].to_string();
    assert!(ignored.contains("unknown token `--nope`"), "{r}");
    let errs = call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--nope", "value": "#fff"}]}),
    );
    assert_eq!(errs["results"][0]["result"], "error");
}

#[test]
fn tokens_and_bindings_are_saved_with_the_project() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px", "backgroundColor": "var(--primary)"}}),
    );
    let id = num(&ab["id"]);
    call(&mut h, "finish_working_on_nodes", json!({}));
    let dir = h.session.project.as_ref().unwrap().dir.clone();

    let mut h2 = exec::SessionHost::new(h.session.store.clone());
    h2.session.open(&mut h2.ed, &dir).unwrap();
    assert_eq!(h2.ed.tokens.iter().count(), 4);
    assert_eq!(
        h2.ed.doc.get(id).unwrap().tokens["backgroundColor"].raw,
        "var(--primary)"
    );
    call(
        &mut h2,
        "set_tokens",
        json!({"tokens": [{"name": "--blue-500", "value": "#10b981"}]}),
    );
    assert_eq!(fill(&h2, id), hex("#10b981"));

    // Manifests written before tokens existed still load.
    let old = r#"{"format":"sketch-rs-project","version":1,"id":"x","name":"Old",
        "created":0,"modified":0,"pages":[{"id":"p","name":"Page 1"}]}"#;
    assert!(Manifest::from_json(old).unwrap().tokens.is_empty());
}

// ------------------------------------------------------------------ inspector token picker

use sketch_rs::mcp::tokens::{link, unlink};
use sketch_rs::model::NodeKind;
use sketch_rs::ui::inspector::apply_unlinking;

/// A palette with type tokens, an auto layout card with plain values and a text layer in it.
fn picker_setup(h: &mut exec::SessionHost) -> (NodeId, NodeId) {
    palette(h);
    call(
        h,
        "create_tokens",
        json!({"tokens": [
            {"type": "fontSize", "name": "--text-lg", "value": "24px"},
            {"type": "fontWeight", "name": "--weight-bold", "value": 700},
        ]}),
    );
    let ab = call(
        h,
        "create_artboard",
        json!({"name": "Card", "styles": {"width": "320px", "height": "200px", "display": "flex",
               "flexDirection": "column", "padding": "4px", "gap": "2px", "backgroundColor": "#ffffff"}}),
    );
    let r = call(
        h,
        "write_html",
        json!({"targetNodeId": ab["id"], "mode": "insert-children",
               "html": r#"<p layer-name="Title" style="font-size:14px; color:#000000">Hello</p>"#}),
    );
    (num(&ab["id"]), num(&r["createdNodeIds"][0]))
}

fn font_size(h: &exec::SessionHost, id: NodeId) -> f64 {
    h.ed.doc.get(id).unwrap().kind.font_size().unwrap()
}

#[test]
fn picking_a_token_links_the_property_and_applies_its_value() {
    let mut h = host();
    let (card, title) = picker_setup(&mut h);
    let undo = h.ed.history.undo_len();

    assert_eq!(
        link(&mut h.ed, &[card], "backgroundColor", "--primary"),
        Ok(1)
    );
    assert_eq!(fill(&h, card), hex("#3b82f6"));
    let r = &h.ed.doc.get(card).unwrap().tokens["backgroundColor"];
    assert_eq!(
        (r.raw.as_str(), r.applied.as_str()),
        ("var(--primary)", "#3b82f6")
    );
    // One undo step per pick, named after the token.
    assert_eq!(h.ed.history.undo_len(), undo + 1);
    assert_eq!(h.ed.history.undo_labels().last(), Some("Link --primary"));

    link(&mut h.ed, &[card], "borderRadius", "--radius-md").unwrap();
    link(&mut h.ed, &[card], "padding", "--space-2").unwrap();
    link(&mut h.ed, &[card], "gap", "--space-2").unwrap();
    let n = h.ed.doc.get(card).unwrap();
    assert_eq!(n.style.corner_radius, 6.0);
    assert_eq!(n.layout.unwrap().padding, [8.0; 4]);
    assert_eq!(n.layout.unwrap().gap, 8.0);
    // Auto layout followed: the title moved in with the padding.
    assert_eq!(h.ed.doc.get(title).unwrap().rect.x, 8.0);

    link(&mut h.ed, &[title], "color", "--primary").unwrap();
    link(&mut h.ed, &[title], "fontSize", "--text-lg").unwrap();
    link(&mut h.ed, &[title], "fontWeight", "--weight-bold").unwrap();
    let t = h.ed.doc.get(title).unwrap();
    assert_eq!(fill(&h, title), hex("#3b82f6"));
    assert_eq!(font_size(&h, title), 24.0);
    assert!(t.text_style.bold);
    assert_eq!(t.tokens.len(), 3);

    // Undo takes back one pick at a time.
    h.ed.undo();
    assert!(!h.ed.doc.get(title).unwrap().text_style.bold);
    assert!(
        !h.ed
            .doc
            .get(title)
            .unwrap()
            .tokens
            .contains_key("fontWeight")
    );
    assert_eq!(font_size(&h, title), 24.0);

    // The wrong type, an unknown token, or a property the layer doesn't have.
    assert!(link(&mut h.ed, &[card], "backgroundColor", "--space-2").is_err());
    assert!(link(&mut h.ed, &[card], "backgroundColor", "--nope").is_err());
    assert_eq!(link(&mut h.ed, &[card], "fontSize", "--text-lg"), Ok(0));
    assert!(!h.ed.doc.get(card).unwrap().tokens.contains_key("fontSize"));
    h.ed.doc.validate().unwrap();
}

#[test]
fn unlinking_keeps_the_value_and_stops_following() {
    let mut h = host();
    let (card, _) = picker_setup(&mut h);
    link(&mut h.ed, &[card], "backgroundColor", "--primary").unwrap();
    let undo = h.ed.history.undo_len();

    assert_eq!(unlink(&mut h.ed, &[card], "backgroundColor"), 1);
    assert!(h.ed.doc.get(card).unwrap().tokens.is_empty());
    assert_eq!(fill(&h, card), hex("#3b82f6"));
    assert_eq!(h.ed.history.undo_len(), undo + 1);
    // Nothing left to unlink: no empty undo step.
    assert_eq!(unlink(&mut h.ed, &[card], "backgroundColor"), 0);
    assert_eq!(h.ed.history.undo_len(), undo + 1);

    let r = call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--blue-500", "value": "#ef4444"}]}),
    );
    assert_eq!(r["layersUpdated"], 0, "{r}");
    assert_eq!(fill(&h, card), hex("#3b82f6"));

    // Undo brings the link back, and with it the token's current value on the next change.
    h.ed.undo();
    assert!(
        h.ed.doc
            .get(card)
            .unwrap()
            .tokens
            .contains_key("backgroundColor")
    );

    // A link written by an agent with the shorthand unlinks the same way.
    call(
        &mut h,
        "update_styles",
        json!({"updates": [{"nodeIds": [format!("{}", card.0)], "styles": {"background": "var(--primary)"}}]}),
    );
    let n = h.ed.doc.get(card).unwrap();
    assert!(n.tokens.contains_key("background"), "{:?}", n.tokens);
    assert_eq!(unlink(&mut h.ed, &[card], "backgroundColor"), 1);
    assert!(h.ed.doc.get(card).unwrap().tokens.is_empty());
}

#[test]
fn editing_a_linked_field_by_hand_unlinks_it_right_away() {
    let mut h = host();
    let (card, title) = picker_setup(&mut h);
    for (prop, name) in [
        ("backgroundColor", "--primary"),
        ("borderRadius", "--radius-md"),
        ("padding", "--space-2"),
        ("gap", "--space-2"),
    ] {
        link(&mut h.ed, &[card], prop, name).unwrap();
    }

    // The fill row's color button, as the inspector applies it.
    apply_unlinking(&mut h.ed, "fills", &[card], &["background"], |n| {
        n.style.fills = vec![Paint::solid(hex("#facc15"))]
    });
    let n = h.ed.doc.get(card).unwrap();
    assert!(!n.tokens.contains_key("backgroundColor"));
    assert!(n.tokens.contains_key("borderRadius"));

    // One padding side typed by hand drops the whole padding link, not the gap.
    apply_unlinking(&mut h.ed, "layout", &[card], &["padding"], |n| {
        n.layout.as_mut().unwrap().padding[0] = 20.0
    });
    apply_unlinking(&mut h.ed, "radius", &[card], &["borderRadius"], |n| {
        n.style.corner_radius = 2.0
    });
    let keys: Vec<_> = h.ed.doc.get(card).unwrap().tokens.keys().cloned().collect();
    assert_eq!(keys, ["gap"]);

    // Text: the Size field and color button go through `style_text`.
    link(&mut h.ed, &[title], "color", "--primary").unwrap();
    link(&mut h.ed, &[title], "fontSize", "--text-lg").unwrap();
    h.ed.selection = vec![title];
    h.ed.style_text("color", |s| s.color = Some(hex("#16a34a")));
    let t = h.ed.doc.get(title).unwrap();
    assert!(!t.tokens.contains_key("color"));
    assert!(t.tokens.contains_key("fontSize"));
    h.ed.style_text("font size", |s| s.size = Some(30.0));
    assert!(h.ed.doc.get(title).unwrap().tokens.is_empty());

    // The hand-set values stay when the tokens change.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [
            {"name": "--blue-500", "value": "#ef4444"},
            {"name": "--space-2", "value": "12px"},
            {"name": "--text-lg", "value": "40px"},
        ]}),
    );
    assert_eq!(fill(&h, card), hex("#facc15"));
    assert_eq!(fill(&h, title), hex("#16a34a"));
    assert_eq!(font_size(&h, title), 30.0);
    let l = h.ed.doc.get(card).unwrap().layout.unwrap();
    assert_eq!(l.padding, [20.0, 8.0, 8.0, 8.0]);
    assert_eq!(l.gap, 12.0);
}

#[test]
fn token_changes_reach_picker_linked_layers() {
    let mut h = host();
    let (card, title) = picker_setup(&mut h);
    link(&mut h.ed, &[card], "backgroundColor", "--primary").unwrap();
    link(&mut h.ed, &[card], "padding", "--space-2").unwrap();
    link(&mut h.ed, &[title], "fontSize", "--text-lg").unwrap();
    let before = h.ed.doc.get(title).unwrap().rect.h;

    let r = call(
        &mut h,
        "set_tokens",
        json!({"tokens": [
            {"name": "--blue-500", "value": "#ef4444"},
            {"name": "--space-2", "value": "16px"},
            {"name": "--text-lg", "value": "48px"},
        ]}),
    );
    assert_eq!(r["layersUpdated"], 2, "{r}");
    assert_eq!(fill(&h, card), hex("#ef4444"));
    assert_eq!(
        h.ed.doc.get(card).unwrap().layout.unwrap().padding,
        [16.0; 4]
    );
    assert_eq!(font_size(&h, title), 48.0);
    let t = h.ed.doc.get(title).unwrap();
    assert!(matches!(t.kind, NodeKind::Text { .. }));
    assert!(t.rect.h > before, "text grew with the font size");
    assert_eq!(t.rect.x, 16.0);

    // Renaming keeps the picker's link.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--primary", "newName": "--brand"}]}),
    );
    assert_eq!(
        h.ed.doc.get(card).unwrap().tokens["backgroundColor"].raw,
        "var(--brand)"
    );
    h.ed.doc.validate().unwrap();
}

// ------------------------------------------------------------------ review fixes

use sketch_rs::editor::shortcuts::Action;

/// One child under a fresh 320 × 200 artboard, written with `html`.
fn child(h: &mut exec::SessionHost, html: &str) -> (Value, NodeId) {
    let ab = call(
        h,
        "create_artboard",
        json!({"name": "Box", "styles": {"width": "320px", "height": "200px"}}),
    );
    let r = call(
        h,
        "write_html",
        json!({"targetNodeId": ab["id"], "mode": "insert-children", "html": html}),
    );
    let id = r["createdNodeIds"][0].clone();
    let n = num(&id);
    (id, n)
}

fn computed(h: &mut exec::SessionHost, id: &Value) -> Value {
    let cs = call(h, "get_computed_styles", json!({"nodeIds": [id]}));
    cs.as_object().unwrap().values().next().unwrap().clone()
}

#[test]
fn relative_font_sizes_follow_token_changes() {
    let mut h = host();
    call(
        &mut h,
        "create_tokens",
        json!({"tokens": [{"type": "fontSize", "name": "--text-lg", "value": "1.5em"}]}),
    );
    let (id, text) = child(&mut h, r#"<p style="font-size:16px">Hello</p>"#);
    call(
        &mut h,
        "update_styles",
        json!({"updates": [{"nodeIds": [id], "styles": {"fontSize": "var(--text-lg)"}}]}),
    );
    assert_eq!(font_size(&h, text), 24.0);
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--text-lg", "value": "2em"}]}),
    );
    // 2em of the 16 px the token was first applied to, still linked.
    assert_eq!(font_size(&h, text), 32.0);
    assert!(h.ed.doc.get(text).unwrap().tokens.contains_key("fontSize"));
}

#[test]
fn right_and_bottom_tokens_move_the_layer() {
    let mut h = host();
    palette(&mut h);
    let (_, dot) = child(
        &mut h,
        r#"<div style="position:absolute; width:40px; height:40px; right: var(--space-2); bottom: var(--space-2)"></div>"#,
    );
    let r = h.ed.doc.get(dot).unwrap().rect;
    assert_eq!((r.x, r.y), (272.0, 152.0));
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--space-2", "value": "16px"}]}),
    );
    let r = h.ed.doc.get(dot).unwrap().rect;
    assert_eq!((r.x, r.y), (264.0, 144.0));
}

#[test]
fn alias_expansion_is_bounded() {
    let mut h = host();
    let mut tokens = vec![json!({"type": "fontFamily", "name": "--f0", "value": "Inter"})];
    for i in 1..=22 {
        let prev = format!("var(--f{})", i - 1);
        tokens.push(json!({"type": "fontFamily", "name": format!("--f{i}"), "value": format!("{prev}, {prev}")}));
    }
    let r = call(&mut h, "create_tokens", json!({ "tokens": tokens }));
    let results = r["results"].as_array().unwrap();
    assert_eq!(results[1]["result"], "created");
    // Each level doubles the value; the first one past the limit is refused, and the ones
    // built on it then name a missing token.
    let first = results
        .iter()
        .position(|e| e["result"] == "error")
        .expect("a value past the limit is refused");
    assert!(
        results[first]["message"]
            .as_str()
            .unwrap()
            .contains("too long"),
        "{}",
        results[first]
    );
    assert!(results[first..].iter().all(|e| e["result"] == "error"));
}

#[test]
fn a_rejected_replacement_keeps_the_link() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px", "backgroundColor": "var(--primary)"}}),
    );
    let id = num(&ab["id"]);
    let r = call(
        &mut h,
        "update_styles",
        json!({"updates": [{"nodeIds": [ab["id"]], "styles": {"backgroundColor": "var(--missing)"}}]}),
    );
    assert!(r.to_string().contains("backgroundColor"), "{r}");
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--blue-500", "value": "#ef4444"}]}),
    );
    assert_eq!(fill(&h, id), hex("#ef4444"));
}

#[test]
fn computed_styles_show_links_under_their_computed_names() {
    let mut h = host();
    palette(&mut h);
    call(
        &mut h,
        "create_tokens",
        json!({"tokens": [{"type": "spacing", "name": "--space-0", "value": 0}]}),
    );
    let (id, _) = child(
        &mut h,
        r#"<div style="width:40px; height:40px; background: var(--primary); display:flex; padding: var(--space-0)"></div>"#,
    );
    let styles = computed(&mut h, &id);
    assert_eq!(styles["backgroundColor"], "var(--primary)", "{styles}");
    assert_eq!(styles["padding"], "var(--space-0)", "{styles}");
}

#[test]
fn layers_from_another_project_or_the_library_drop_their_links() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px", "backgroundColor": "var(--primary)"}}),
    );
    let id = num(&ab["id"]);
    let linked = h.ed.doc.get(id).unwrap().clone();

    // Copy, then paste into a project whose `--primary` means something else.
    h.ed.selection = vec![id];
    h.ed.run(Action::Copy);
    h.session.create(&mut h.ed, "Other").unwrap();
    call(
        &mut h,
        "create_tokens",
        json!({"tokens": [{"type": "color", "name": "--primary", "value": "#000000"}]}),
    );
    h.ed.run(Action::Paste);
    let pasted = h.ed.selection[0];
    assert!(h.ed.doc.get(pasted).unwrap().tokens.is_empty());
    assert_eq!(fill(&h, pasted), hex("#3b82f6"));
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--primary", "value": "#ffffff"}]}),
    );
    assert_eq!(fill(&h, pasted), hex("#3b82f6"));

    // Library items are shared by every project.
    let item = sketch_rs::library::LibItem {
        id: "x".into(),
        name: "Card".into(),
        nodes: vec![linked.clone()],
        roots: vec![linked.id],
    };
    let ids =
        h.ed.insert_library_item(&item, sketch_rs::geom::v2(500.0, 500.0));
    assert!(h.ed.doc.get(ids[0]).unwrap().tokens.is_empty());
}

#[test]
fn anchored_layers_follow_size_tokens() {
    let mut h = host();
    palette(&mut h);
    call(
        &mut h,
        "create_tokens",
        json!({"tokens": [{"type": "spacing", "name": "--w", "value": "40px"}]}),
    );
    let (_, dot) = child(
        &mut h,
        r#"<div style="position:absolute; width: var(--w); height:40px; right: var(--space-2); top:0"></div>"#,
    );
    assert_eq!(h.ed.doc.get(dot).unwrap().rect.x, 272.0);
    // Only the size changes: the layer stays 8 px from the right edge.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--w", "value": "60px"}]}),
    );
    assert_eq!(h.ed.doc.get(dot).unwrap().rect.x, 252.0);
    // Both change at once: the offset uses the new width.
    call(
        &mut h,
        "set_tokens",
        json!({"tokens": [{"name": "--w", "value": "80px"}, {"name": "--space-2", "value": "16px"}]}),
    );
    let n = h.ed.doc.get(dot).unwrap();
    assert_eq!((n.rect.x, n.rect.w), (224.0, 80.0));
    assert!(n.tokens.contains_key("right"));
}

#[test]
fn pasting_into_a_duplicated_project_drops_the_links() {
    let mut h = host();
    palette(&mut h);
    let ab = call(
        &mut h,
        "create_artboard",
        json!({"name": "A", "styles": {"width": "100px", "height": "100px", "backgroundColor": "var(--primary)"}}),
    );
    let id = num(&ab["id"]);
    call(&mut h, "finish_working_on_nodes", json!({}));
    h.session.save(&mut h.ed).unwrap();
    let dir = h.session.project.as_ref().unwrap().dir.clone();

    // Within the project, a copy keeps its link.
    h.ed.selection = vec![id];
    h.ed.run(Action::Copy);
    h.ed.run(Action::Paste);
    let same = h.ed.selection[0];
    assert!(
        h.ed.doc
            .get(same)
            .unwrap()
            .tokens
            .contains_key("backgroundColor")
    );

    // The duplicate shares page ids but its tokens can drift apart.
    let copy = h.session.store.duplicate(&dir).unwrap();
    h.session.open(&mut h.ed, &copy).unwrap();
    h.ed.run(Action::Paste);
    let pasted = h.ed.selection[0];
    assert!(h.ed.doc.get(pasted).unwrap().tokens.is_empty());
}

#[test]
fn copies_inside_a_document_outside_a_project_keep_their_links() {
    let mut a = sketch_rs::editor::Editor::new(sketch_rs::model::Document::default());
    a.tokens
        .create(
            sketch_rs::tokens::TokenType::Color,
            "--primary",
            "#3b82f6",
            "",
        )
        .unwrap();
    let mut n = sketch_rs::model::Node::new(
        NodeId(0),
        NodeKind::Rect,
        sketch_rs::geom::Rect::new(0.0, 0.0, 40.0, 40.0),
    );
    n.tokens.insert(
        "backgroundColor".into(),
        sketch_rs::tokens::TokenRef {
            raw: "var(--primary)".into(),
            applied: "#3b82f6".into(),
            base: None,
        },
    );
    let id = a.add_node(n, None);
    a.selection = vec![id];
    a.run(Action::Duplicate);
    let dup = a.selection[0];
    assert_ne!(dup, id);
    assert!(
        a.doc
            .get(dup)
            .unwrap()
            .tokens
            .contains_key("backgroundColor")
    );

    // Another document doesn't share the id, so a paste there drops the link.
    a.run(Action::Copy);
    a.load(sketch_rs::model::Document::default(), None, None);
    a.run(Action::Paste);
    let pasted = a.selection[0];
    assert!(a.doc.get(pasted).unwrap().tokens.is_empty());
}
