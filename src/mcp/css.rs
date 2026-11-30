//! CSS ↔ node styles for the MCP tools.
//!
//! Agents describe styles the way Paper's MCP server expects them: React-style camelCase CSS
//! property maps (`{"backgroundColor": "#fff", "padding": "20px"}`) or inline `style="..."`
//! attributes. This module maps the subset that has a Sketch equivalent onto `Style`,
//! `TextStyle`, `AutoLayout` and `LayoutChild`, reports the rest as ignored, and turns nodes
//! back into CSS for `get_computed_styles` / `get_jsx`.

use crate::geom::v2;
use crate::model::rough::{FillStyle, Rough};
use crate::model::{
    Align, AutoLayout, BlendMode, Color, Direction, Filter, FilterKind, ImageMode, LineStyle, Node,
    NodeKind, Outline, Paint, Shadow, ShadowMode, Sizing, Stop, TextAlign,
};
use serde_json::{Map, Value};

/// An ordered list of `(camelCaseProperty, value)` pairs.
pub type Styles = Vec<(String, String)>;

/// `background-color` → `backgroundColor`; camelCase passes through.
pub fn camel(prop: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in prop.trim().chars() {
        if c == '-' {
            up = !out.is_empty();
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse an inline `style` attribute (`a: b; c: d`), respecting parentheses and quotes.
pub fn parse_inline(s: &str) -> Styles {
    let mut out = Vec::new();
    for decl in split_top(s, ';') {
        if let Some((k, v)) = decl.split_once(':') {
            let (k, v) = (k.trim(), v.trim().trim_end_matches("!important").trim());
            if !k.is_empty() && !v.is_empty() {
                out.push((camel(k), v.to_string()));
            }
        }
    }
    out
}

/// A JSON style object (`{"padding": 8, "color": "#000"}`) as styles. Numbers become px for
/// lengths and stay unitless for the few unitless properties.
pub fn from_json(v: &Value) -> Result<Styles, String> {
    let Some(m) = v.as_object() else {
        return Err("styles must be an object".into());
    };
    Ok(m.iter()
        .filter_map(|(k, v)| {
            let s = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => {
                    let unitless = matches!(
                        camel(k).as_str(),
                        "opacity"
                            | "fontWeight"
                            | "lineHeight"
                            | "flexGrow"
                            | "flexShrink"
                            | "zIndex"
                            | "roughness"
                            | "seed"
                            | "bowing"
                    );
                    if unitless {
                        n.to_string()
                    } else {
                        format!("{n}px")
                    }
                }
                Value::Bool(b) => b.to_string(),
                Value::Null => return None,
                other => other.to_string(),
            };
            Some((camel(k), s))
        })
        .collect())
}

/// Split on `sep` outside parentheses and quotes.
pub fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut cur) = (0i32, None::<char>, String::new());
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Split on whitespace outside parentheses (`1px solid rgb(0, 0, 0)` → 3 parts).
pub fn split_ws(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut cur) = (0i32, String::new());
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

// ------------------------------------------------------------------------------ values

/// A CSS length in px. `em` is relative to `font_size`; percentages are returned as `None`
/// (use [`percent`]).
pub fn length(s: &str, font_size: f64) -> Option<f64> {
    let s = s.trim();
    let num = |t: &str| t.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    if s == "0" {
        return Some(0.0);
    }
    if let Some(t) = s.strip_suffix("px") {
        return num(t);
    }
    if let Some(t) = s.strip_suffix("rem") {
        return num(t).map(|v| v * 16.0);
    }
    if let Some(t) = s.strip_suffix("em") {
        return num(t).map(|v| v * font_size);
    }
    if let Some(t) = s.strip_suffix("pt") {
        return num(t).map(|v| v * 4.0 / 3.0);
    }
    num(s)
}

pub fn percent(s: &str) -> Option<f64> {
    s.trim()
        .strip_suffix('%')
        .and_then(|t| t.trim().parse::<f64>().ok())
        .map(|v| v / 100.0)
}

/// 1–4 value shorthand (padding, border-radius): top/tl, right/tr, bottom/br, left/bl.
pub fn four(s: &str, font_size: f64) -> Option<[f64; 4]> {
    let v: Vec<f64> = split_ws(s)
        .iter()
        .map(|p| length(p, font_size))
        .collect::<Option<_>>()?;
    Some(match v.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d, ..] => [*a, *b, *c, *d],
        [] => return None,
    })
}

const NAMED: &[(&str, u32)] = &[
    ("black", 0x000000),
    ("white", 0xffffff),
    ("red", 0xff0000),
    ("green", 0x008000),
    ("lime", 0x00ff00),
    ("blue", 0x0000ff),
    ("yellow", 0xffff00),
    ("orange", 0xffa500),
    ("purple", 0x800080),
    ("pink", 0xffc0cb),
    ("gray", 0x808080),
    ("grey", 0x808080),
    ("lightgray", 0xd3d3d3),
    ("lightgrey", 0xd3d3d3),
    ("darkgray", 0xa9a9a9),
    ("darkgrey", 0xa9a9a9),
    ("silver", 0xc0c0c0),
    ("navy", 0x000080),
    ("teal", 0x008080),
    ("aqua", 0x00ffff),
    ("cyan", 0x00ffff),
    ("magenta", 0xff00ff),
    ("fuchsia", 0xff00ff),
    ("maroon", 0x800000),
    ("olive", 0x808000),
    ("brown", 0xa52a2a),
    ("indigo", 0x4b0082),
    ("violet", 0xee82ee),
    ("gold", 0xffd700),
    ("coral", 0xff7f50),
    ("salmon", 0xfa8072),
    ("tomato", 0xff6347),
    ("crimson", 0xdc143c),
    ("skyblue", 0x87ceeb),
    ("steelblue", 0x4682b4),
    ("royalblue", 0x4169e1),
    ("dodgerblue", 0x1e90ff),
    ("tan", 0xd2b48c),
    ("beige", 0xf5f5dc),
    ("ivory", 0xfffff0),
    ("whitesmoke", 0xf5f5f5),
    ("gainsboro", 0xdcdcdc),
    ("slategray", 0x708090),
    ("darkslategray", 0x2f4f4f),
    ("forestgreen", 0x228b22),
    ("seagreen", 0x2e8b57),
    ("mintcream", 0xf5fffa),
    ("lavender", 0xe6e6fa),
    ("rebeccapurple", 0x663399),
];

fn channel(s: &str, scale: f64) -> Option<f64> {
    let s = s.trim();
    match percent(s) {
        Some(p) => Some(p * scale),
        None => s.parse::<f64>().ok(),
    }
}

fn alpha(s: Option<&String>) -> Option<f64> {
    match s {
        None => Some(1.0),
        Some(a) => channel(a, 1.0),
    }
}

fn to_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn func_args(s: &str) -> Option<(String, Vec<String>)> {
    let open = s.find('(')?;
    let name = s[..open].trim().to_ascii_lowercase();
    let inner = s[open + 1..].strip_suffix(')')?;
    // Both `rgb(1, 2, 3, .5)` and `rgb(1 2 3 / .5)`.
    let parts: Vec<String> = if inner.contains(',') {
        inner.split(',').map(|p| p.trim().to_string()).collect()
    } else {
        let (main, a) = match inner.split_once('/') {
            Some((m, a)) => (m, Some(a.trim().to_string())),
            None => (inner, None),
        };
        let mut v: Vec<String> = main.split_whitespace().map(String::from).collect();
        v.extend(a);
        v
    };
    Some((name, parts))
}

fn hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    let h = h.rem_euclid(360.0) / 360.0;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |t: f64| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

fn oklab_to_srgb(l: f64, a: f64, b: f64) -> [f64; 3] {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    let lin = [
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701 * s3,
    ];
    lin.map(|c| {
        if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// Parse a CSS color: hex, `rgb[a]()`, `hsl[a]()`, `oklch()`, `oklab()`, named colors and
/// `transparent`.
pub fn color(s: &str) -> Option<Color> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    if lower == "transparent" || lower == "none" {
        return Some(Color::TRANSPARENT);
    }
    if let Some(h) = s.strip_prefix('#') {
        let h: String = match h.len() {
            3 | 4 => h.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => h.to_string(),
            _ => return None,
        };
        return Color::from_hex(&format!("#{h}"));
    }
    if let Some((_, rgb)) = NAMED.iter().find(|(n, _)| *n == lower) {
        return Some(Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8));
    }
    let (name, a) = func_args(&lower)?;
    let rgb = match name.as_str() {
        "rgb" | "rgba" if a.len() >= 3 => [
            channel(&a[0], 255.0)? / 255.0,
            channel(&a[1], 255.0)? / 255.0,
            channel(&a[2], 255.0)? / 255.0,
        ],
        "hsl" | "hsla" if a.len() >= 3 => {
            let h = a[0].trim_end_matches("deg").parse::<f64>().ok()?;
            let sat = percent(&a[1]).or_else(|| a[1].parse::<f64>().ok().map(|v| v / 100.0))?;
            let l = percent(&a[2]).or_else(|| a[2].parse::<f64>().ok().map(|v| v / 100.0))?;
            hsl(h, sat, l)
        }
        "oklch" if a.len() >= 3 => {
            let l = channel(&a[0], 1.0)?;
            let c = channel(&a[1], 0.4)?;
            let h = a[2]
                .trim_end_matches("deg")
                .parse::<f64>()
                .ok()?
                .to_radians();
            oklab_to_srgb(l, c * h.cos(), c * h.sin())
        }
        "oklab" if a.len() >= 3 => oklab_to_srgb(
            channel(&a[0], 1.0)?,
            channel(&a[1], 0.4)?,
            channel(&a[2], 0.4)?,
        ),
        _ => return None,
    };
    let al = alpha(a.get(3))?;
    Some(Color::rgba(
        to_u8(rgb[0]),
        to_u8(rgb[1]),
        to_u8(rgb[2]),
        to_u8(al),
    ))
}

/// `rgba()` text for a color (hex when opaque).
pub fn color_css(c: Color) -> String {
    if c.a == 255 {
        c.to_hex()
    } else {
        format!(
            "rgba({}, {}, {}, {})",
            c.r,
            c.g,
            c.b,
            (c.a as f64 / 255.0 * 1000.0).round() / 1000.0
        )
    }
}

/// `linear-gradient(...)` / `radial-gradient(...)` as a paint.
pub fn gradient(s: &str) -> Option<Paint> {
    let (name, _) = func_args(s)?;
    let open = s.find('(')?;
    let inner = s[open + 1..].trim().strip_suffix(')')?;
    let args = split_top(inner, ',');
    let mut stops_src: &[String] = &args;
    let mut angle = 180.0f64; // to bottom
    if name == "linear-gradient" {
        let first = args.first()?.to_ascii_lowercase();
        if let Some(d) = first.strip_suffix("deg") {
            angle = d.trim().parse().ok()?;
            stops_src = &args[1..];
        } else if let Some(dir) = first.strip_prefix("to ") {
            let (mut x, mut y) = (0.0f64, 0.0f64);
            for w in dir.split_whitespace() {
                match w {
                    "top" => y = -1.0,
                    "bottom" => y = 1.0,
                    "left" => x = -1.0,
                    "right" => x = 1.0,
                    _ => {}
                }
            }
            angle = x.atan2(-y).to_degrees();
            stops_src = &args[1..];
        }
    } else if name == "radial-gradient" {
        if args
            .first()
            .is_some_and(|a| color(&split_ws(a)[0]).is_none())
        {
            stops_src = &args[1..];
        }
    } else {
        return None;
    }
    let n = stops_src.len();
    if n == 0 {
        return None;
    }
    let mut stops = Vec::new();
    for (i, st) in stops_src.iter().enumerate() {
        let parts = split_ws(st);
        let c = color(parts.first()?)?;
        let pos = parts.get(1).and_then(|p| percent(p)).unwrap_or(if n == 1 {
            0.0
        } else {
            i as f64 / (n - 1) as f64
        });
        stops.push(Stop { pos, color: c });
    }
    if stops.len() == 1 {
        stops.push(stops[0]);
        stops[1].pos = 1.0;
    }
    Some(if name == "linear-gradient" {
        let r = angle.to_radians();
        let d = v2(r.sin() * 0.5, -r.cos() * 0.5);
        Paint::Linear {
            stops,
            from: v2(0.5 - d.x, 0.5 - d.y),
            to: v2(0.5 + d.x, 0.5 + d.y),
        }
    } else {
        Paint::Radial {
            stops,
            center: v2(0.5, 0.5),
            radius: v2(0.5, 0.5),
        }
    })
}

fn gradient_css(p: &Paint) -> Option<String> {
    let stops = |s: &[Stop]| {
        s.iter()
            .map(|s| format!("{} {}%", color_css(s.color), (s.pos * 100.0).round()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match p {
        Paint::Linear { stops: s, from, to } => {
            let a = (to.x - from.x)
                .atan2(-(to.y - from.y))
                .to_degrees()
                .rem_euclid(360.0);
            Some(format!("linear-gradient({}deg, {})", a.round(), stops(s)))
        }
        Paint::Radial { stops: s, .. } => Some(format!("radial-gradient({})", stops(s))),
        _ => None,
    }
}

/// `url(...)` target.
pub fn url(s: &str) -> Option<String> {
    let inner = s.trim().strip_prefix("url(")?.strip_suffix(')')?;
    Some(inner.trim().trim_matches(['"', '\'']).to_string())
}

// ------------------------------------------------------------------------------ apply

/// Where the node sits, for properties whose meaning depends on the parent.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    /// The parent's auto layout (None = free positioning or page root).
    pub parent_layout: Option<AutoLayout>,
    /// The parent's size (for percentages and right/bottom).
    pub parent_size: Option<(f64, f64)>,
}

/// What `apply` did besides changing the node.
#[derive(Debug, Default)]
pub struct Applied {
    /// Properties with no effect in Sketch (reported back to the agent).
    pub ignored: Vec<String>,
    /// Image URL to resolve and use as the top fill (resolved by the caller).
    pub image: Option<(String, ImageMode)>,
    /// `right` / `bottom` offsets to resolve once the size is known.
    pub right: Option<f64>,
    pub bottom: Option<f64>,
    /// Keys removed from `other_css` by `none` or an empty value (not reported as ignored).
    pub removed: Vec<String>,
}

fn axis_set(n: &mut Node, axis: usize, s: Sizing) {
    n.layout_child.sizing[axis] = s;
}

fn layout_mut(n: &mut Node) -> &mut AutoLayout {
    n.layout.get_or_insert(AutoLayout {
        direction: Direction::Horizontal,
        gap: 0.0,
        cross_gap: 0.0,
        padding: [0.0; 4],
        ..AutoLayout::default()
    })
}

fn set_text_flag(n: &mut Node, f: impl Fn(&mut crate::model::TextSpan)) {
    let len = n.kind.text().map_or(0, |t| t.chars().count());
    if len > 0 {
        n.text_style.apply_range(0, len, f);
    }
}

fn set_size(n: &mut Node, axis: usize, v: &str, ctx: &Context, a: &mut Applied, key: &str) {
    let fs = n.kind.font_size().unwrap_or(16.0);
    let v = v.trim();
    let is_text = matches!(n.kind, NodeKind::Text { .. });
    match v {
        "fit-content" | "auto" | "max-content" | "min-content" => {
            if is_text {
                if axis == 0
                    && let NodeKind::Text { auto_width, .. } = &mut n.kind
                {
                    *auto_width = true;
                }
                axis_set(n, axis, Sizing::Fixed);
            } else {
                axis_set(n, axis, Sizing::Hug);
            }
        }
        _ => {
            if let Some(p) = percent(v) {
                if ctx.parent_layout.is_some() && p >= 0.999 {
                    axis_set(n, axis, Sizing::Fill);
                    if axis == 0
                        && let NodeKind::Text { auto_width, .. } = &mut n.kind
                    {
                        *auto_width = false;
                    }
                } else if let Some(ps) = ctx.parent_size {
                    let size = if axis == 0 { ps.0 } else { ps.1 } * p;
                    resize_axis(n, axis, size);
                    axis_set(n, axis, Sizing::Fixed);
                } else {
                    a.ignored.push(key.into());
                }
            } else if let Some(px) = length(v, fs) {
                resize_axis(n, axis, px.max(0.0));
                axis_set(n, axis, Sizing::Fixed);
            } else {
                a.ignored.push(key.into());
            }
        }
    }
}

fn resize_axis(n: &mut Node, axis: usize, size: f64) {
    let mut r = n.rect;
    if axis == 0 {
        r.w = size;
        if let NodeKind::Text { auto_width, .. } = &mut n.kind {
            *auto_width = false;
        }
    } else {
        r.h = size;
    }
    if matches!(n.kind, NodeKind::Text { .. }) {
        n.rect = r;
    } else {
        n.set_rect_scaling(r);
    }
}

fn align_of(v: &str) -> Option<Align> {
    Some(match v.trim() {
        "flex-start" | "start" | "left" | "top" | "normal" | "stretch" | "baseline" => Align::Start,
        "center" => Align::Center,
        "flex-end" | "end" | "right" | "bottom" => Align::End,
        _ => return None,
    })
}

fn rough_mut(n: &mut Node) -> &mut Rough {
    let seed = (n.id.0 as u32).wrapping_mul(2_654_435_761).max(1);
    n.style.rough.get_or_insert(Rough {
        seed,
        ..Rough::default()
    })
}

/// Apply styles to a node. Layout-dependent properties use `ctx`; text properties apply to
/// text and sticky nodes; box properties to everything else.
pub fn apply(n: &mut Node, styles: &[(String, String)], ctx: &Context) -> Applied {
    let mut a = Applied::default();
    // Design tokens: `var(--name)` resolves against the active token scope, and the node
    // remembers the original text so it can follow later changes to the token.
    let resolved = crate::tokens::bind(&mut n.tokens, styles, &mut a.ignored);
    let styles = resolved.as_slice();
    // Font size first: `em` values elsewhere depend on it.
    if let Some((_, v)) = styles.iter().rev().find(|(k, _)| k == "fontSize") {
        let cur = n.kind.font_size().unwrap_or(16.0);
        if let Some(px) = length(v, cur).filter(|p| *p > 0.0) {
            match &mut n.kind {
                NodeKind::Text { font_size, .. } | NodeKind::Sticky { font_size, .. } => {
                    *font_size = px
                }
                _ => {}
            }
        }
    }
    let is_text = n.kind.text().is_some();
    let fs = n.kind.font_size().unwrap_or(16.0);
    for (k, v) in styles {
        let v = v.trim();
        let lower = v.to_ascii_lowercase();
        let ok = match k.as_str() {
            "fontSize" => true, // applied above; inherited by text children
            "width" => {
                set_size(n, 0, v, ctx, &mut a, k);
                true
            }
            "height" => {
                set_size(n, 1, v, ctx, &mut a, k);
                true
            }
            "left" | "x" => match length(v, fs) {
                Some(x) => {
                    n.rect.x = x;
                    true
                }
                None => false,
            },
            "top" | "y" => match length(v, fs) {
                Some(y) => {
                    n.rect.y = y;
                    true
                }
                None => false,
            },
            "right" => {
                a.right = length(v, fs);
                a.right.is_some()
            }
            "bottom" => {
                a.bottom = length(v, fs);
                a.bottom.is_some()
            }
            "position" => {
                match lower.as_str() {
                    "absolute" | "fixed" => n.layout_child.absolute = true,
                    _ => n.layout_child.absolute = false,
                }
                true
            }
            "display" => match lower.as_str() {
                "none" => {
                    n.visible = false;
                    true
                }
                "flex" | "inline-flex" if n.is_frame() => {
                    n.visible = true;
                    layout_mut(n);
                    true
                }
                "block" | "inline-block" | "flex" | "inline-flex" => {
                    n.visible = true;
                    true
                }
                _ => false,
            },
            "visibility" => {
                n.visible = lower != "hidden";
                true
            }
            "flexDirection" if n.is_frame() => {
                layout_mut(n).direction = if lower.starts_with("column") {
                    Direction::Vertical
                } else {
                    Direction::Horizontal
                };
                true
            }
            "flexWrap" if n.is_frame() => {
                layout_mut(n).wrap = lower.starts_with("wrap");
                true
            }
            "gap" if n.is_frame() => {
                let parts = split_ws(v);
                match (
                    parts.first().and_then(|p| length(p, fs)),
                    parts.get(1).and_then(|p| length(p, fs)),
                ) {
                    (Some(r), c) => {
                        let l = layout_mut(n);
                        // CSS: `gap: row column`. Main-axis gap is the column gap in a row.
                        let c = c.unwrap_or(r);
                        if l.direction == Direction::Horizontal {
                            l.gap = c;
                            l.cross_gap = r;
                        } else {
                            l.gap = r;
                            l.cross_gap = c;
                        }
                        true
                    }
                    _ => false,
                }
            }
            "rowGap" | "columnGap" if n.is_frame() => match length(v, fs) {
                Some(g) => {
                    let l = layout_mut(n);
                    let main_is_row = l.direction == Direction::Horizontal;
                    if (k == "columnGap") == main_is_row {
                        l.gap = g;
                    } else {
                        l.cross_gap = g;
                    }
                    true
                }
                None => false,
            },
            "padding" if n.is_frame() => match four(v, fs) {
                Some(p) => {
                    layout_mut(n).padding = p;
                    true
                }
                None => false,
            },
            "paddingTop" | "paddingRight" | "paddingBottom" | "paddingLeft" if n.is_frame() => {
                match length(v, fs) {
                    Some(p) => {
                        let i = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"]
                            .iter()
                            .position(|x| x == k)
                            .unwrap();
                        layout_mut(n).padding[i] = p;
                        true
                    }
                    None => false,
                }
            }
            "paddingInline" | "paddingBlock" if n.is_frame() => {
                let parts: Vec<f64> = split_ws(v).iter().filter_map(|p| length(p, fs)).collect();
                match parts.as_slice() {
                    [a0, rest @ ..] => {
                        let b0 = rest.first().copied().unwrap_or(*a0);
                        let l = layout_mut(n);
                        if k == "paddingInline" {
                            l.padding[3] = *a0;
                            l.padding[1] = b0;
                        } else {
                            l.padding[0] = *a0;
                            l.padding[2] = b0;
                        }
                        true
                    }
                    _ => false,
                }
            }
            "justifyContent" if n.is_frame() => {
                let l = layout_mut(n);
                if matches!(
                    lower.as_str(),
                    "space-between" | "space-around" | "space-evenly"
                ) {
                    l.gap_auto = true;
                    true
                } else if let Some(al) = align_of(&lower) {
                    l.gap_auto = false;
                    l.align_main = al;
                    true
                } else {
                    false
                }
            }
            "alignItems" if n.is_frame() => match align_of(&lower) {
                Some(al) => {
                    layout_mut(n).align_cross = al;
                    true
                }
                None => false,
            },
            "flexGrow" | "flex" => {
                let grow = split_ws(v)
                    .first()
                    .and_then(|g| g.parse::<f64>().ok())
                    .unwrap_or(0.0);
                match ctx.parent_layout {
                    Some(pl) => {
                        let ma = if pl.direction == Direction::Horizontal {
                            0
                        } else {
                            1
                        };
                        if grow > 0.0 {
                            axis_set(n, ma, Sizing::Fill);
                            if ma == 0
                                && let NodeKind::Text { auto_width, .. } = &mut n.kind
                            {
                                *auto_width = false;
                            }
                        }
                        true
                    }
                    None => false,
                }
            }
            "alignSelf" => match ctx.parent_layout {
                Some(pl) if lower == "stretch" => {
                    let ca = if pl.direction == Direction::Horizontal {
                        1
                    } else {
                        0
                    };
                    axis_set(n, ca, Sizing::Fill);
                    if ca == 0
                        && let NodeKind::Text { auto_width, .. } = &mut n.kind
                    {
                        *auto_width = false;
                    }
                    true
                }
                _ => false,
            },
            "flexShrink" | "flexBasis" | "boxSizing" | "minWidth" | "minHeight" | "maxWidth"
            | "maxHeight" | "zIndex" | "cursor" | "whiteSpace" | "fontFamily" | "wordBreak"
            | "overflowWrap" => {
                // Accepted without an equivalent; harmless. fontFamily: Inter is the only face.
                if matches!(
                    k.as_str(),
                    "minWidth" | "minHeight" | "maxWidth" | "maxHeight"
                ) {
                    capture_other(n, k, v, &mut a);
                    false
                } else {
                    true
                }
            }
            "overflow" if n.is_frame() => {
                if let NodeKind::Frame { clip } = &mut n.kind {
                    *clip = matches!(lower.as_str(), "hidden" | "clip" | "scroll" | "auto");
                }
                true
            }
            "backgroundColor" | "background" | "backgroundImage" | "fill" if !is_text => {
                apply_background(n, k, v, &mut a)
            }
            "backgroundColor" | "background"
                if is_text && matches!(n.kind, NodeKind::Sticky { .. }) =>
            {
                apply_background(n, k, v, &mut a)
            }
            "backgroundSize" | "objectFit" => {
                let mode = match lower.as_str() {
                    "contain" => ImageMode::Fit,
                    "100% 100%" | "fill" => ImageMode::Stretch,
                    "auto" | "none" => ImageMode::Tile,
                    _ => ImageMode::Fill,
                };
                if let Some((_, m)) = &mut a.image {
                    *m = mode;
                }
                for p in n.style.fills.iter_mut() {
                    if let Paint::Image { mode: m, .. } = p {
                        *m = mode;
                    }
                }
                true
            }
            "backgroundPosition" | "backgroundRepeat" | "objectPosition" => true,
            "color" if is_text => match color(v) {
                Some(c) => {
                    if matches!(n.kind, NodeKind::Sticky { .. }) {
                        // Sticky text color lives in the spans; the fill is the paper.
                        set_text_flag(n, |s| s.color = Some(c));
                    } else {
                        n.style.set_fill(Some(c));
                    }
                    true
                }
                None => false,
            },
            "color" => true, // inherited by text children; meaningless on boxes
            "fontWeight" if is_text => {
                let w = match lower.as_str() {
                    "bold" | "bolder" => 700.0,
                    "normal" | "lighter" => 400.0,
                    _ => v.parse().unwrap_or(400.0),
                };
                n.text_style.bold = w >= 600.0;
                true
            }
            "fontStyle" if is_text => {
                n.text_style.italic = lower == "italic" || lower == "oblique";
                true
            }
            "lineHeight" if is_text => {
                let lh = if lower == "normal" {
                    None
                } else if let Some(p) = percent(v) {
                    Some(p)
                } else if v.ends_with("px") || v.ends_with("em") || v.ends_with("rem") {
                    length(v, fs).map(|px| px / fs)
                } else {
                    v.parse::<f64>().ok()
                };
                n.text_style.line_height = lh.filter(|x| *x > 0.0);
                lh.is_some() || lower == "normal"
            }
            "letterSpacing" if is_text => {
                match length(v, fs).or((lower == "normal").then_some(0.0)) {
                    Some(ls) => {
                        n.text_style.letter_spacing = ls;
                        true
                    }
                    None => false,
                }
            }
            "textAlign" if is_text => {
                let al = match lower.as_str() {
                    "center" => TextAlign::Center,
                    "right" | "end" => TextAlign::Right,
                    _ => TextAlign::Left,
                };
                if let NodeKind::Text { align, .. } = &mut n.kind {
                    *align = al;
                }
                true
            }
            "textDecoration" | "textDecorationLine" if is_text => {
                let u = lower.contains("underline");
                let s = lower.contains("line-through");
                set_text_flag(n, |sp| {
                    sp.underline = Some(u);
                    sp.strike = Some(s);
                });
                true
            }
            "fontWeight" | "fontStyle" | "lineHeight" | "letterSpacing" | "textAlign"
            | "textDecoration" => true, // inherited by text children
            "border" => apply_border(n, v, fs),
            "borderTop" | "borderRight" | "borderBottom" | "borderLeft" => {
                let side = ["borderTop", "borderRight", "borderBottom", "borderLeft"]
                    .iter()
                    .position(|s| s == k)
                    .unwrap_or(0);
                apply_border_side(n, side, v, fs)
            }
            "borderTopWidth" | "borderRightWidth" | "borderBottomWidth" | "borderLeftWidth" => {
                let side = [
                    "borderTopWidth",
                    "borderRightWidth",
                    "borderBottomWidth",
                    "borderLeftWidth",
                ]
                .iter()
                .position(|s| s == k)
                .unwrap_or(0);
                match length(v, fs) {
                    Some(w) if w >= 0.0 => {
                        let mut sides = n.style.stroke_sides.unwrap_or([n.style.stroke_width; 4]);
                        sides[side] = w;
                        set_sides(n, sides);
                        true
                    }
                    _ => false,
                }
            }
            "outline" => apply_outline(n, v, fs),
            "outlineWidth" => match length(v, fs) {
                Some(w) if w >= 0.0 => {
                    n.style.outline.get_or_insert_with(Default::default).width = w;
                    true
                }
                _ => false,
            },
            "outlineOffset" => match length(v, fs) {
                Some(o) => {
                    n.style.outline.get_or_insert_with(Default::default).offset = o;
                    true
                }
                None => false,
            },
            "outlineColor" => match color(v) {
                Some(c) => {
                    n.style.outline.get_or_insert_with(Default::default).color = c;
                    true
                }
                None => false,
            },
            "outlineStyle" => {
                match outline_style(&lower) {
                    Some(st) => n.style.outline.get_or_insert_with(Default::default).style = st,
                    None => n.style.outline = None,
                }
                true
            }
            "filter" => match filter_list(v, fs, true) {
                Some((list, drops)) => {
                    n.style.filters = list;
                    // A drop-shadow() replaces the outer shadows and switches them to follow
                    // the drawn shape; no drop-shadow() hands them back to the box.
                    if !drops.is_empty() || n.style.shadow_mode == ShadowMode::Drop {
                        n.style.shadows.retain(|s| s.inset);
                        n.style.shadows.extend(drops.iter().copied());
                        n.style.shadow_mode = if drops.is_empty() {
                            ShadowMode::Box
                        } else {
                            ShadowMode::Drop
                        };
                    }
                    true
                }
                None => false,
            },
            "backdropFilter" => match filter_list(v, fs, false) {
                Some((list, _)) => {
                    n.style.backdrop_filters = list;
                    true
                }
                None => false,
            },
            "boxShadow" => match shadows(v, fs) {
                Some(list) => {
                    if list.iter().any(|s| !s.inset) {
                        n.style.shadow_mode = ShadowMode::Box;
                    }
                    n.style.shadows = list;
                    true
                }
                None => false,
            },
            "borderColor" if split_ws(v).len() > 1 => match side_colors(v) {
                Some(c) => {
                    set_side_colors(n, c);
                    true
                }
                None => false,
            },
            "borderTopColor" | "borderRightColor" | "borderBottomColor" | "borderLeftColor" => {
                let side = ["borderTopColor", "borderRightColor", "borderBottomColor"]
                    .iter()
                    .position(|x| x == k)
                    .unwrap_or(3);
                match color(v) {
                    Some(c) => {
                        let mut cols = n
                            .style
                            .stroke_side_colors
                            .unwrap_or_else(|| [n.style.stroke.unwrap_or(Color::INK); 4]);
                        cols[side] = c;
                        set_side_colors(n, cols);
                        true
                    }
                    None => false,
                }
            }
            "WebkitTextStroke" | "webkitTextStroke" | "textStroke" => apply_text_stroke(n, v, fs),
            "WebkitTextStrokeWidth" | "webkitTextStrokeWidth" | "textStrokeWidth" => {
                match length(v, fs) {
                    Some(w) if w >= 0.0 => {
                        n.style
                            .text_stroke
                            .get_or_insert_with(Default::default)
                            .width = w;
                        true
                    }
                    _ => false,
                }
            }
            "WebkitTextStrokeColor" | "webkitTextStrokeColor" | "textStrokeColor" => match color(v)
            {
                Some(c) => {
                    n.style
                        .text_stroke
                        .get_or_insert_with(Default::default)
                        .color = c;
                    true
                }
                None => false,
            },
            "paintOrder" => {
                // `stroke` first means the stroke paints under the fill.
                let first = lower.split_whitespace().next().unwrap_or("");
                let above = !(first == "stroke" || first == "markers");
                match first {
                    "normal" | "fill" | "stroke" | "markers" => {
                        if let Some(t) = n.style.text_stroke.as_mut() {
                            t.above_fill = above;
                        } else if !above {
                            n.style.text_stroke = Some(crate::model::TextStroke {
                                width: 0.0,
                                above_fill: false,
                                ..Default::default()
                            });
                        }
                        true
                    }
                    _ => false,
                }
            }
            "borderColor" | "stroke" => match color(v) {
                Some(c) => {
                    n.style.stroke = (c.a > 0).then_some(c);
                    n.style.stroke_side_colors = None;
                    if n.style.stroke_width <= 0.0 {
                        n.style.stroke_width = 1.0;
                    }
                    true
                }
                None => false,
            },
            "borderWidth" => match four(v, fs) {
                Some(w) if w.iter().all(|x| *x >= 0.0) => {
                    n.style.stroke_align = crate::model::StrokeAlign::Inside;
                    set_sides(n, w);
                    if w.iter().any(|x| *x > 0.0) && n.style.stroke.is_none() {
                        n.style.stroke = Some(Color::INK);
                    }
                    true
                }
                _ => false,
            },
            "strokeWidth" => match length(v, fs) {
                Some(w) => {
                    n.style.stroke_width = w;
                    n.style.stroke_sides = None;
                    if w > 0.0 && n.style.stroke.is_none() {
                        n.style.stroke = Some(Color::INK);
                    }
                    true
                }
                None => false,
            },
            "borderStyle" | "strokeStyle" => {
                set_dash(n, &lower);
                true
            }
            "strokeDasharray" => {
                n.style.dash = split_ws(&v.replace(',', " "))
                    .iter()
                    .filter_map(|p| length(p, fs))
                    .collect();
                true
            }
            "borderRadius" => match four(v, fs) {
                Some(r) if r.iter().all(|x| *x == r[0]) => {
                    n.style.corner_radius = r[0];
                    n.style.radii = None;
                    true
                }
                Some(r) => {
                    n.style.radii = Some(r);
                    true
                }
                None => match percent(v) {
                    Some(p) => {
                        n.style.corner_radius = n.rect.w.min(n.rect.h) * p;
                        true
                    }
                    None => false,
                },
            },
            "borderTopLeftRadius"
            | "borderTopRightRadius"
            | "borderBottomRightRadius"
            | "borderBottomLeftRadius" => match length(v, fs) {
                Some(r) => {
                    let i = [
                        "borderTopLeftRadius",
                        "borderTopRightRadius",
                        "borderBottomRightRadius",
                        "borderBottomLeftRadius",
                    ]
                    .iter()
                    .position(|x| x == k)
                    .unwrap();
                    let mut rr = n.style.corner_radii();
                    rr[i] = r;
                    n.style.radii = Some(rr);
                    true
                }
                None => false,
            },
            "opacity" => match v.parse::<f64>().ok().or(percent(v)) {
                Some(o) => {
                    n.style.opacity = o.clamp(0.0, 1.0);
                    true
                }
                None => false,
            },
            "mixBlendMode" => match BlendMode::ALL.iter().find(|b| b.css() == lower) {
                Some(b) => {
                    n.style.blend = *b;
                    true
                }
                None => false,
            },
            // Excalidraw-style hand-drawn rendering (Sketch extensions).
            "sketch" | "handDrawn" => {
                if matches!(lower.as_str(), "true" | "1" | "on" | "yes") {
                    rough_mut(n);
                } else {
                    n.style.rough = None;
                }
                true
            }
            "roughness" | "sloppiness" => {
                let r = match lower.as_str() {
                    "architect" => Some(0.0),
                    "artist" => Some(1.0),
                    "cartoonist" => Some(2.0),
                    _ => v.parse::<f64>().ok(),
                };
                match r {
                    Some(r) => {
                        rough_mut(n).roughness = r.clamp(0.0, 4.0);
                        true
                    }
                    None => false,
                }
            }
            "fillStyle" => {
                let fsty = match lower.as_str() {
                    "hachure" => Some(FillStyle::Hachure),
                    "cross-hatch" | "crosshatch" => Some(FillStyle::CrossHatch),
                    "solid" => Some(FillStyle::Solid),
                    "zigzag" => Some(FillStyle::Zigzag),
                    "dots" => Some(FillStyle::Dots),
                    _ => None,
                };
                match fsty {
                    Some(f) => {
                        rough_mut(n).fill_style = f;
                        true
                    }
                    None => false,
                }
            }
            "bowing" => match v.parse::<f64>() {
                Ok(b) => {
                    rough_mut(n).bowing = b;
                    true
                }
                Err(_) => false,
            },
            "seed" => match v.parse::<u32>() {
                Ok(s) => {
                    rough_mut(n).seed = s.max(1);
                    true
                }
                Err(_) => false,
            },
            _ => {
                // No mapping at all (not a layout property that failed its guard): keep the
                // declaration in `other_css` so it survives, and still report it.
                if !GUARDED.contains(&k.as_str()) {
                    capture_other(n, k, v, &mut a);
                }
                false
            }
        };
        if !ok && !a.ignored.contains(k) && !a.removed.contains(k) {
            a.ignored.push(k.clone());
        }
    }
    // A token reference on a property Sketch can't use would never have an effect.
    n.tokens.retain(|k, _| !a.ignored.contains(k));
    a
}

/// Properties with an arm in `apply` that only fires for some layers (frames, text). A
/// declaration for another kind of layer falls through to the catch-all, but Sketch deliberately
/// replaces these (auto layout, text style, fills), so they are not kept as other styles.
const GUARDED: &[&str] = &[
    "flexDirection",
    "flexWrap",
    "gap",
    "rowGap",
    "columnGap",
    "padding",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "paddingLeft",
    "paddingInline",
    "paddingBlock",
    "justifyContent",
    "alignItems",
    "overflow",
    "backgroundColor",
    "background",
    "backgroundImage",
    "fill",
    "color",
    "fontWeight",
    "fontStyle",
    "lineHeight",
    "letterSpacing",
    "textAlign",
    "textDecoration",
    "textDecorationLine",
];

/// Store (or replace) one declaration in `other_css`. `none` or an empty value removes it;
/// removing something that was stored counts as handled, anything else stays "unsupported".
fn capture_other(n: &mut Node, key: &str, value: &str, a: &mut Applied) {
    let key = camel(key);
    let value = value.trim();
    let list = &mut n.style.other_css;
    let at = list.iter().position(|(k, _)| *k == key);
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        if let Some(i) = at {
            list.remove(i);
            a.removed.push(key);
        }
    } else if let Some(i) = at {
        list[i].1 = value.to_string();
    } else {
        list.push((key, value.to_string()));
    }
}

/// `textStroke` → `text-stroke`; vendor prefixes keep their leading dash.
pub fn kebab(key: &str) -> String {
    let mut out = String::new();
    for c in key.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    for p in ["webkit-", "moz-", "ms-", "o-"] {
        if out.starts_with(p) {
            out.insert(0, '-');
            break;
        }
    }
    out
}

/// SVG presentation attributes that are safe to pass through on a group. Properties Sketch
/// already writes itself (fill, stroke, opacity, transform, filter, clip, mask) stay out.
const SVG_PRESENTATION: &[&str] = &[
    "clip-rule",
    "color-interpolation",
    "color-interpolation-filters",
    "color-rendering",
    "cursor",
    "dominant-baseline",
    "fill-rule",
    "font-size-adjust",
    "font-stretch",
    "font-variant",
    "image-rendering",
    "marker-start",
    "marker-mid",
    "marker-end",
    "paint-order",
    "pointer-events",
    "shape-rendering",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dashoffset",
    "text-anchor",
    "text-rendering",
    "vector-effect",
    "word-spacing",
    "writing-mode",
];

/// ` name="value"` attributes for the declarations that are valid SVG presentation attributes.
/// Everything else is skipped, as are values that reference other resources.
pub fn svg_attrs(other: &[(String, String)]) -> String {
    let mut out = String::new();
    for (k, v) in other {
        let name = kebab(k);
        if !SVG_PRESENTATION.contains(&name.as_str()) || v.to_ascii_lowercase().contains("url(") {
            continue;
        }
        let v = v
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;");
        out.push_str(&format!(" {name}=\"{v}\""));
    }
    out
}

fn set_dash(n: &mut Node, style: &str) {
    let w = n.style.stroke_width.max(1.0);
    n.style.dash = match style {
        "dashed" => vec![w * 4.0, w * 3.0],
        "dotted" => vec![w, w * 2.0],
        _ => Vec::new(),
    };
}

/// Set the four border widths: equal sides become the plain stroke width, unequal sides
/// become `stroke_sides` (the stroke width then holds the largest, for plain renderers).
fn set_sides(n: &mut Node, w: [f64; 4]) {
    if w.iter().all(|x| *x == w[0]) {
        n.style.stroke_width = w[0];
        n.style.stroke_sides = None;
    } else {
        n.style.stroke_width = w.iter().cloned().fold(0.0, f64::max);
        n.style.stroke_sides = Some(w);
    }
}

/// `border-top` (and friends): width for one side, color and style for the whole border.
fn apply_border_side(n: &mut Node, side: usize, v: &str, fs: f64) -> bool {
    let lower = v.to_ascii_lowercase();
    let mut sides = n.style.stroke_sides.unwrap_or([n.style.stroke_width; 4]);
    if lower == "none" || lower == "0" {
        sides[side] = 0.0;
        set_sides(n, sides);
        return true;
    }
    let mut any = false;
    let mut style = None;
    for p in split_ws(v) {
        if let Some(w) = length(&p, fs) {
            sides[side] = w;
            any = true;
        } else if let Some(c) = color(&p) {
            n.style.stroke = (c.a > 0).then_some(c);
            any = true;
        } else if matches!(p.as_str(), "solid" | "dashed" | "dotted" | "double") {
            style = Some(p);
            any = true;
        }
    }
    if any {
        set_sides(n, sides);
        if n.style.stroke.is_none() && !lower.contains("transparent") {
            n.style.stroke = Some(Color::INK);
        }
        n.style.stroke_align = crate::model::StrokeAlign::Inside;
        if let Some(st) = style {
            set_dash(n, &st);
        }
    }
    any
}

/// `border-color` with 1 to 4 values (top, right, bottom, left).
fn side_colors(v: &str) -> Option<[Color; 4]> {
    let c: Vec<Color> = split_ws(v)
        .iter()
        .map(|p| color(p))
        .collect::<Option<_>>()?;
    Some(match c.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return None,
    })
}

/// Set the four border colors: equal sides become the plain border color.
fn set_side_colors(n: &mut Node, c: [Color; 4]) {
    if c.iter().all(|x| *x == c[0]) {
        n.style.stroke = (c[0].a > 0).then_some(c[0]);
        n.style.stroke_side_colors = None;
    } else {
        n.style.stroke_side_colors = Some(c);
        if n.style.stroke.is_none() {
            n.style.stroke = Some(c[0]);
        }
    }
    if n.style.stroke_width <= 0.0 && n.style.stroke_sides.is_none() {
        n.style.stroke_width = 1.0;
    }
}

/// `-webkit-text-stroke: <width> <color>` or `none`. `paint-order` is a separate property.
fn apply_text_stroke(n: &mut Node, v: &str, fs: f64) -> bool {
    if v.eq_ignore_ascii_case("none") || v == "0" {
        n.style.text_stroke = None;
        return true;
    }
    let mut t = n.style.text_stroke.unwrap_or_default();
    let mut any = false;
    for p in split_ws(v) {
        if let Some(w) = length(&p, fs) {
            t.width = w.max(0.0);
        } else if let Some(c) = color(&p) {
            t.color = c;
        } else {
            return false;
        }
        any = true;
    }
    if any {
        t.visible = true;
        n.style.text_stroke = Some(t);
    }
    any
}

fn outline_style(s: &str) -> Option<LineStyle> {
    match s {
        "none" | "hidden" => None,
        "dashed" => Some(LineStyle::Dashed),
        "dotted" => Some(LineStyle::Dotted),
        _ => Some(LineStyle::Solid),
    }
}

/// `outline: <width> <style> <color>` or `none`. The offset is a separate property and is kept.
fn apply_outline(n: &mut Node, v: &str, fs: f64) -> bool {
    let lower = v.to_ascii_lowercase();
    if lower == "none" || lower == "0" || lower == "hidden" {
        n.style.outline = None;
        return true;
    }
    let mut o = Outline {
        offset: n.style.outline.map_or(0.0, |o| o.offset),
        ..Outline::default()
    };
    let mut any = false;
    for p in split_ws(v) {
        let word = p.to_ascii_lowercase();
        if let Some(w) = length(&p, fs) {
            o.width = w.max(0.0);
        } else if let Some(w) = match word.as_str() {
            "thin" => Some(1.0),
            "medium" => Some(3.0),
            "thick" => Some(5.0),
            _ => None,
        } {
            o.width = w;
        } else if let Some(c) = color(&p) {
            o.color = c;
        } else if matches!(
            word.as_str(),
            "solid"
                | "dashed"
                | "dotted"
                | "double"
                | "groove"
                | "ridge"
                | "inset"
                | "outset"
                | "auto"
        ) {
            o.style = outline_style(&word).unwrap_or(LineStyle::Solid);
        } else {
            return false;
        }
        any = true;
    }
    if any {
        n.style.outline = Some(o);
    }
    any
}

fn angle(s: &str) -> Option<f64> {
    let s = s.trim();
    let num = |t: &str| t.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    if let Some(t) = s.strip_suffix("deg") {
        return num(t);
    }
    if let Some(t) = s.strip_suffix("grad") {
        return num(t).map(|v| v * 0.9);
    }
    if let Some(t) = s.strip_suffix("turn") {
        return num(t).map(|v| v * 360.0);
    }
    if let Some(t) = s.strip_suffix("rad") {
        return num(t).map(f64::to_degrees);
    }
    (s == "0").then_some(0.0)
}

/// `filter` / `backdrop-filter`: `none` or a space-separated list of blur(), brightness(),
/// contrast(), grayscale(), hue-rotate(), invert(), saturate() and sepia(). With `allow_drop`
/// (the layer `filter` only), `drop-shadow(x y [blur] [color])` comes back as outer shadows.
pub fn filter_list(v: &str, fs: f64, allow_drop: bool) -> Option<(Vec<Filter>, Vec<Shadow>)> {
    if v.trim().eq_ignore_ascii_case("none") {
        return Some((Vec::new(), Vec::new()));
    }
    let (mut list, mut drops) = (Vec::new(), Vec::new());
    for item in split_ws(v) {
        let open = item.find('(')?;
        let inner = item[open + 1..].strip_suffix(')')?.trim();
        let name = item[..open].to_ascii_lowercase();
        let amount = |default: f64| -> Option<f64> {
            if inner.is_empty() {
                return Some(default);
            }
            let v = match percent(inner) {
                Some(p) => p * 100.0,
                None => inner.parse::<f64>().ok()? * 100.0,
            };
            (v.is_finite() && v >= 0.0).then_some(v)
        };
        let (kind, value) = match name.as_str() {
            "blur" => (
                FilterKind::Blur,
                if inner.is_empty() {
                    0.0
                } else {
                    length(inner, fs).filter(|v| *v >= 0.0)?
                },
            ),
            "brightness" => (FilterKind::Brightness, amount(100.0)?),
            "contrast" => (FilterKind::Contrast, amount(100.0)?),
            "saturate" => (FilterKind::Saturate, amount(100.0)?),
            "grayscale" => (FilterKind::Grayscale, amount(100.0)?.min(100.0)),
            "invert" => (FilterKind::Invert, amount(100.0)?.min(100.0)),
            "sepia" => (FilterKind::Sepia, amount(100.0)?.min(100.0)),
            "hue-rotate" => (
                FilterKind::HueRotate,
                if inner.is_empty() { 0.0 } else { angle(inner)? },
            ),
            "drop-shadow" if allow_drop => {
                let mut sh = Shadow {
                    color: Color::BLACK,
                    ..Shadow::default()
                };
                let mut nums = Vec::new();
                for p in split_ws(inner) {
                    if let Some(l) = length(&p, fs) {
                        nums.push(l);
                    } else {
                        sh.color = color(&p)?;
                    }
                }
                match nums.as_slice() {
                    [x, y] => (sh.x, sh.y, sh.blur) = (*x, *y, 0.0),
                    [x, y, b] if *b >= 0.0 => (sh.x, sh.y, sh.blur) = (*x, *y, *b),
                    _ => return None,
                }
                drops.push(sh);
                continue;
            }
            _ => return None,
        };
        list.push(Filter {
            kind,
            value: (value * 1000.0).round() / 1000.0,
            visible: true,
        });
    }
    (!list.is_empty() || !drops.is_empty()).then_some((list, drops))
}

/// One filter as CSS: `blur(4px)`, `grayscale(50%)`, `hue-rotate(90deg)`.
fn filter_css(f: &Filter) -> String {
    let num = |v: f64| {
        let r = (v * 100.0).round() / 100.0;
        if r == r.trunc() {
            format!("{}", r as i64)
        } else {
            format!("{r}")
        }
    };
    match f.kind {
        FilterKind::Blur => format!("blur({})", px(f.value)),
        FilterKind::HueRotate => format!("hue-rotate({}deg)", num(f.value)),
        k => {
            let name = match k {
                FilterKind::Brightness => "brightness",
                FilterKind::Contrast => "contrast",
                FilterKind::Grayscale => "grayscale",
                FilterKind::Invert => "invert",
                FilterKind::Saturate => "saturate",
                _ => "sepia",
            };
            format!("{name}({}%)", num(f.value))
        }
    }
}

/// `box-shadow`: a comma-separated list of `[inset] x y [blur [spread]] [color]`, or `none`.
pub fn shadows(v: &str, fs: f64) -> Option<Vec<Shadow>> {
    if v.trim().eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for item in split_top(v, ',') {
        let mut sh = Shadow {
            color: Color::BLACK,
            ..Shadow::default()
        };
        let mut nums = Vec::new();
        for p in split_ws(&item) {
            if p.eq_ignore_ascii_case("inset") {
                sh.inset = true;
            } else if let Some(l) = length(&p, fs) {
                nums.push(l);
            } else {
                sh.color = color(&p)?;
            }
        }
        match nums.as_slice() {
            [x, y] => (sh.x, sh.y, sh.blur, sh.spread) = (*x, *y, 0.0, 0.0),
            [x, y, b] => (sh.x, sh.y, sh.blur, sh.spread) = (*x, *y, *b, 0.0),
            [x, y, b, s] => (sh.x, sh.y, sh.blur, sh.spread) = (*x, *y, *b, *s),
            _ => return None,
        }
        if sh.blur < 0.0 {
            return None;
        }
        out.push(sh);
    }
    (!out.is_empty()).then_some(out)
}

fn apply_border(n: &mut Node, v: &str, fs: f64) -> bool {
    let lower = v.to_ascii_lowercase();
    if lower == "none" || lower == "0" {
        n.style.stroke = None;
        n.style.stroke_sides = None;
        return true;
    }
    let mut any = false;
    let mut style = "solid".to_string();
    for p in split_ws(v) {
        if let Some(w) = length(&p, fs) {
            n.style.stroke_width = w;
            n.style.stroke_sides = None;
            any = true;
        } else if let Some(c) = color(&p) {
            n.style.stroke = (c.a > 0).then_some(c);
            any = true;
        } else if matches!(p.as_str(), "solid" | "dashed" | "dotted" | "double") {
            style = p;
            any = true;
        }
    }
    if any {
        if n.style.stroke.is_none() && !lower.contains("transparent") {
            n.style.stroke = Some(Color::INK);
        }
        n.style.stroke_align = crate::model::StrokeAlign::Inside;
        set_dash(n, &style);
    }
    any
}

fn apply_background(n: &mut Node, k: &str, v: &str, a: &mut Applied) -> bool {
    let lower = v.to_ascii_lowercase();
    if lower == "none" || lower == "transparent" {
        if k != "backgroundImage" {
            n.style.fills.clear();
        } else {
            n.style.fills.retain(|p| matches!(p, Paint::Solid { .. }));
        }
        return true;
    }
    // Layers: the first CSS layer is on top; ours are bottom to top.
    let mut fills = Vec::new();
    for layer in split_top(v, ',').iter().rev() {
        if let Some(c) = color(layer) {
            fills.push(Paint::solid(c));
        } else if let Some(g) = gradient(layer) {
            fills.push(g);
        } else if let Some(u) = url(layer) {
            a.image = Some((u, ImageMode::Fill));
        } else if let Some(c) = split_ws(layer).iter().find_map(|p| color(p)) {
            // `background: #fff no-repeat` and similar shorthands.
            fills.push(Paint::solid(c));
        } else {
            return false;
        }
    }
    if k == "backgroundImage" {
        // Keep the solid background color below the image/gradient layers.
        n.style.fills.retain(|p| matches!(p, Paint::Solid { .. }));
        n.style.fills.extend(fills);
    } else {
        n.style.fills = fills;
    }
    true
}

// ------------------------------------------------------------------------------ read back

fn px(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{}px", r as i64)
    } else {
        format!("{r}px")
    }
}

fn align_css(a: Align) -> &'static str {
    match a {
        Align::Start => "flex-start",
        Align::Center => "center",
        Align::End => "flex-end",
    }
}

/// The node's styles as camelCase CSS (what `get_computed_styles` returns).
pub fn computed(n: &Node, parent_layout: Option<&AutoLayout>, is_root: bool) -> Map<String, Value> {
    let mut m = Map::new();
    let mut put = |k: &str, v: String| {
        m.insert(k.into(), Value::String(v));
    };
    let in_flow = parent_layout.is_some() && !n.layout_child.absolute;
    if !in_flow && !is_root {
        put("position", "absolute".into());
    }
    if !in_flow {
        put("left", px(n.rect.x));
        put("top", px(n.rect.y));
    }
    let size_css = |axis: usize, v: f64| match n.layout_child.sizing[axis] {
        Sizing::Hug => "fit-content".to_string(),
        Sizing::Fill if parent_layout.is_some() => "100%".to_string(),
        _ => px(v),
    };
    if let NodeKind::Text { auto_width, .. } = &n.kind {
        if *auto_width {
            put("width", "fit-content".into());
        } else {
            put("width", size_css(0, n.rect.w));
        }
        put("height", "fit-content".into());
    } else {
        put("width", size_css(0, n.rect.w));
        put("height", size_css(1, n.rect.h));
    }
    if let Some(pl) = parent_layout
        && in_flow
    {
        let ma = if pl.direction == Direction::Horizontal {
            0
        } else {
            1
        };
        if n.layout_child.sizing[ma] == Sizing::Fill {
            put("flexGrow", "1".into());
        }
        if n.layout_child.sizing[1 - ma] == Sizing::Fill {
            put("alignSelf", "stretch".into());
        }
        put("flexShrink", "0".into());
    }
    if let Some(l) = &n.layout {
        put("display", "flex".into());
        put(
            "flexDirection",
            if l.direction == Direction::Vertical {
                "column"
            } else {
                "row"
            }
            .into(),
        );
        if l.wrap {
            put("flexWrap", "wrap".into());
        }
        if l.gap_auto {
            put("justifyContent", "space-between".into());
        } else {
            put("justifyContent", align_css(l.align_main).into());
            put("gap", px(l.gap));
        }
        put("alignItems", align_css(l.align_cross).into());
        let p = l.padding;
        if p.iter().any(|x| *x != 0.0) {
            put(
                "padding",
                if p.iter().all(|x| *x == p[0]) {
                    px(p[0])
                } else {
                    format!("{} {} {} {}", px(p[0]), px(p[1]), px(p[2]), px(p[3]))
                },
            );
        }
    }
    if let NodeKind::Frame { clip: true } = n.kind {
        put("overflow", "hidden".into());
    }
    if !n.visible {
        put("display", "none".into());
    }
    match &n.kind {
        NodeKind::Text {
            font_size, align, ..
        } => {
            put("fontFamily", "Inter".into());
            put("fontSize", px(*font_size));
            put(
                "fontWeight",
                if n.text_style.bold { "700" } else { "400" }.into(),
            );
            if n.text_style.italic {
                put("fontStyle", "italic".into());
            }
            if let Some(lh) = n.text_style.line_height {
                put("lineHeight", px(lh * font_size));
            }
            if n.text_style.letter_spacing != 0.0 {
                put(
                    "letterSpacing",
                    format!(
                        "{}em",
                        (n.text_style.letter_spacing / font_size * 1000.0).round() / 1000.0
                    ),
                );
            }
            put(
                "textAlign",
                match align {
                    TextAlign::Left => "left",
                    TextAlign::Center => "center",
                    TextAlign::Right => "right",
                }
                .into(),
            );
            if let Some(c) = n.style.fill() {
                put("color", color_css(c));
            }
        }
        _ => {
            let layers: Vec<String> = n
                .style
                .fills
                .iter()
                .rev()
                .filter_map(|p| match p {
                    Paint::Solid { color } => Some(color_css(*color)),
                    Paint::Image { asset, .. } => Some(format!("url(paper-asset://{asset})")),
                    g => gradient_css(g),
                })
                .collect();
            if layers.len() == 1 && matches!(n.style.fills[0], Paint::Solid { .. }) {
                put("backgroundColor", layers[0].clone());
            } else if !layers.is_empty() {
                put("background", layers.join(", "));
            }
        }
    }
    if let Some(s) = n.style.stroke
        && n.style.stroke_width > 0.0
    {
        let kind = if n.style.dash.is_empty() {
            "solid"
        } else if n.style.dash[0] <= n.style.stroke_width * 1.5 {
            "dotted"
        } else {
            "dashed"
        };
        if let Some(w) = n.style.stroke_sides {
            put("borderStyle", kind.into());
            put("borderColor", color_css(s));
            if let Some(c) = n.style.stroke_side_colors {
                put("borderTopColor", color_css(c[0]));
                put("borderRightColor", color_css(c[1]));
                put("borderBottomColor", color_css(c[2]));
                put("borderLeftColor", color_css(c[3]));
            }
            for (key, v) in [
                "borderTopWidth",
                "borderRightWidth",
                "borderBottomWidth",
                "borderLeftWidth",
            ]
            .iter()
            .zip(w)
            {
                put(key, px(v));
            }
        } else {
            put(
                "border",
                format!("{} {kind} {}", px(n.style.stroke_width), color_css(s)),
            );
            if let Some(c) = n.style.stroke_side_colors {
                put("borderTopColor", color_css(c[0]));
                put("borderRightColor", color_css(c[1]));
                put("borderBottomColor", color_css(c[2]));
                put("borderLeftColor", color_css(c[3]));
            }
        }
    }
    if let Some(o) = n.style.outline
        && o.visible
        && o.width > 0.0
    {
        let kind = match o.style {
            LineStyle::Solid => "solid",
            LineStyle::Dashed => "dashed",
            LineStyle::Dotted => "dotted",
        };
        put(
            "outline",
            format!("{} {kind} {}", px(o.width), color_css(o.color)),
        );
        if o.offset != 0.0 {
            put("outlineOffset", px(o.offset));
        }
    }
    // Layer filters, with drop shadows (which follow the drawn shape) as drop-shadow().
    let drop = n.style.shadow_mode == ShadowMode::Drop;
    let mut layer: Vec<String> = n
        .style
        .filters
        .iter()
        .filter(|f| f.visible)
        .map(filter_css)
        .collect();
    if drop {
        layer.extend(
            n.style
                .shadows
                .iter()
                .filter(|s| s.visible && !s.inset)
                .map(|s| {
                    format!(
                        "drop-shadow({} {} {} {})",
                        px(s.x),
                        px(s.y),
                        px(s.blur),
                        color_css(s.color)
                    )
                }),
        );
    }
    if !layer.is_empty() {
        put("filter", layer.join(" "));
    }
    let backdrop: Vec<String> = n
        .style
        .backdrop_filters
        .iter()
        .filter(|f| f.visible)
        .map(filter_css)
        .collect();
    if !backdrop.is_empty() {
        put("backdropFilter", backdrop.join(" "));
    }
    let shadow_css: Vec<String> = n
        .style
        .shadows
        .iter()
        .filter(|s| s.visible && (s.inset || !drop))
        .map(|s| {
            format!(
                "{}{} {} {} {} {}",
                if s.inset { "inset " } else { "" },
                px(s.x),
                px(s.y),
                px(s.blur),
                px(s.spread),
                color_css(s.color)
            )
        })
        .collect();
    if !shadow_css.is_empty() {
        put("boxShadow", shadow_css.join(", "));
    }
    if let Some(r) = n.style.radii {
        put(
            "borderRadius",
            format!("{} {} {} {}", px(r[0]), px(r[1]), px(r[2]), px(r[3])),
        );
    } else if n.style.corner_radius > 0.0 {
        put("borderRadius", px(n.style.corner_radius));
    }
    if n.style.opacity < 1.0 {
        put(
            "opacity",
            format!("{}", (n.style.opacity * 1000.0).round() / 1000.0),
        );
    }
    if n.style.blend != BlendMode::Normal {
        put("mixBlendMode", n.style.blend.css().into());
    }
    if let Some(r) = n.style.rough {
        put("sketch", "true".into());
        put("roughness", format!("{}", r.roughness));
        put(
            "fillStyle",
            match r.fill_style {
                FillStyle::Hachure => "hachure",
                FillStyle::CrossHatch => "cross-hatch",
                FillStyle::Solid => "solid",
                FillStyle::Zigzag => "zigzag",
                FillStyle::Dots => "dots",
            }
            .into(),
        );
    }
    if let Some(t) = n.style.text_stroke
        && t.visible
        && t.width > 0.0
    {
        m.insert(
            "WebkitTextStroke".into(),
            Value::String(format!("{} {}", px(t.width), color_css(t.color))),
        );
        m.insert(
            "paintOrder".into(),
            Value::String(
                if t.above_fill {
                    "normal"
                } else {
                    "stroke fill"
                }
                .into(),
            ),
        );
    }
    for (k, v) in &n.style.other_css {
        m.entry(k.clone())
            .or_insert_with(|| Value::String(v.clone()));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::NodeId;

    #[test]
    fn colors() {
        assert_eq!(color("#fff"), Some(Color::WHITE));
        assert_eq!(
            color("#11223380"),
            Some(Color::rgba(0x11, 0x22, 0x33, 0x80))
        );
        assert_eq!(color("rgb(255, 0, 0)"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(
            color("rgba(0 0 255 / 50%)"),
            Some(Color::rgba(0, 0, 255, 128))
        );
        assert_eq!(color("hsl(120, 100%, 25%)"), Some(Color::rgb(0, 128, 0)));
        assert_eq!(color("RebeccaPurple"), Some(Color::rgb(0x66, 0x33, 0x99)));
        let w = color("oklch(1 0 0)").unwrap();
        assert!(w.r >= 254 && w.g >= 254 && w.b >= 254, "{w:?}");
        assert_eq!(color("nonsense"), None);
    }

    #[test]
    fn inline_and_json_styles() {
        let s = parse_inline("background-color: rgb(1, 2, 3); padding:4px 8px ;font-family:'A; B'");
        assert_eq!(s[0], ("backgroundColor".into(), "rgb(1, 2, 3)".into()));
        assert_eq!(s[1], ("padding".into(), "4px 8px".into()));
        assert_eq!(s[2].1, "'A; B'");
        let j = from_json(&serde_json::json!({"width": 10, "opacity": 0.5})).unwrap();
        assert!(j.contains(&("width".into(), "10px".into())));
        assert!(j.contains(&("opacity".into(), "0.5".into())));
    }

    #[test]
    fn frame_styles_map_to_auto_layout() {
        let mut n = Node::new(
            NodeId(1),
            NodeKind::Frame { clip: false },
            Rect::new(0.0, 0.0, 10.0, 10.0),
        );
        let a = apply(
            &mut n,
            &parse_inline(
                "display:flex; flex-direction:column; gap:12px; padding:8px 16px; \
                 justify-content:center; align-items:flex-end; width:320px; height:fit-content; \
                 background:#ff0000; border:2px dashed #000; border-radius:12px; box-shadow: 0 0 1px red",
            ),
            &Context::default(),
        );
        let l = n.layout.unwrap();
        assert_eq!(l.direction, Direction::Vertical);
        assert_eq!(l.gap, 12.0);
        assert_eq!(l.padding, [8.0, 16.0, 8.0, 16.0]);
        assert_eq!((l.align_main, l.align_cross), (Align::Center, Align::End));
        assert_eq!(n.rect.w, 320.0);
        assert_eq!(n.layout_child.sizing[1], Sizing::Hug);
        assert_eq!(n.style.fill(), Some(Color::rgb(255, 0, 0)));
        assert_eq!(n.style.stroke_width, 2.0);
        assert!(!n.style.dash.is_empty());
        assert_eq!(n.style.corner_radius, 12.0);
        assert!(a.ignored.is_empty(), "{:?}", a.ignored);
        assert_eq!(n.style.shadows.len(), 1);
        let back = computed(&n, None, true);
        assert_eq!(back["flexDirection"], "column");
        assert_eq!(back["borderRadius"], "12px");
    }

    #[test]
    fn gradients_and_sketch() {
        let Some(Paint::Linear { stops, from, to }) = gradient("linear-gradient(90deg, red, blue)")
        else {
            panic!()
        };
        assert_eq!(stops.len(), 2);
        assert!((from.x - 0.0).abs() < 1e-9 && (to.x - 1.0).abs() < 1e-9);
        let mut n = Node::new(NodeId(3), NodeKind::Rect, Rect::new(0.0, 0.0, 10.0, 10.0));
        apply(
            &mut n,
            &parse_inline("roughness: 2; fill-style: cross-hatch"),
            &Context::default(),
        );
        let r = n.style.rough.unwrap();
        assert_eq!((r.roughness, r.fill_style), (2.0, FillStyle::CrossHatch));
    }

    fn rect() -> Node {
        Node::new(NodeId(9), NodeKind::Rect, Rect::new(0.0, 0.0, 10.0, 10.0))
    }

    #[test]
    fn filters_round_trip_through_css() {
        let mut n = Node::new(NodeId(1), NodeKind::Rect, Rect::new(0.0, 0.0, 10.0, 10.0));
        let a = apply(
            &mut n,
            &parse_inline(
                "filter: blur(4px) grayscale(50%); backdrop-filter: blur(8px) hue-rotate(0.25turn) brightness(1.5)",
            ),
            &Context::default(),
        );
        assert!(a.ignored.is_empty(), "{:?}", a.ignored);
        assert_eq!(n.style.filters.len(), 2);
        assert_eq!(n.style.filters[1].kind, FilterKind::Grayscale);
        assert_eq!(n.style.filters[1].value, 50.0);
        assert_eq!(n.style.backdrop_filters[1].value, 90.0);
        assert_eq!(n.style.backdrop_filters[2].value, 150.0);
        let c = computed(&n, None, true);
        assert_eq!(c["filter"], "blur(4px) grayscale(50%)");
        assert_eq!(
            c["backdropFilter"],
            "blur(8px) hue-rotate(90deg) brightness(150%)"
        );
        // none clears; garbage is reported and leaves the list alone.
        let a = apply(
            &mut n,
            &parse_inline("filter: sparkle(3)"),
            &Context::default(),
        );
        assert_eq!(a.ignored, vec!["filter".to_string()]);
        assert_eq!(n.style.filters.len(), 2);
        apply(&mut n, &parse_inline("filter: none"), &Context::default());
        assert!(n.style.filters.is_empty());
        assert!(!computed(&n, None, true).contains_key("filter"));
    }

    #[test]
    fn drop_shadow_filter_becomes_a_drop_mode_shadow() {
        let mut n = Node::new(NodeId(1), NodeKind::Rect, Rect::new(0.0, 0.0, 10.0, 10.0));
        let a = apply(
            &mut n,
            &parse_inline("filter: blur(2px) drop-shadow(1px 2px 3px #ff0000)"),
            &Context::default(),
        );
        assert!(a.ignored.is_empty(), "{:?}", a.ignored);
        assert_eq!(n.style.shadow_mode, ShadowMode::Drop);
        assert_eq!(n.style.shadows.len(), 1);
        assert_eq!((n.style.shadows[0].x, n.style.shadows[0].blur), (1.0, 3.0));
        let c = computed(&n, None, true);
        assert_eq!(c["filter"], "blur(2px) drop-shadow(1px 2px 3px #ff0000)");
        assert!(!c.contains_key("boxShadow"));
        // A backdrop-filter has no drop-shadow.
        let a = apply(
            &mut n,
            &parse_inline("backdrop-filter: drop-shadow(1px 1px)"),
            &Context::default(),
        );
        assert_eq!(a.ignored, vec!["backdropFilter".to_string()]);
    }

    #[test]
    fn box_shadow_lists() {
        let mut n = rect();
        let a = apply(
            &mut n,
            &parse_inline(
                "box-shadow: 0 2px 4px rgba(0,0,0,0.4), inset 1px 2px 3px 4px #ff0000, 5px 6px blue",
            ),
            &Context::default(),
        );
        assert!(a.ignored.is_empty());
        let s = &n.style.shadows;
        assert_eq!(s.len(), 3);
        assert!(!s[0].inset);
        assert_eq!(
            (s[0].x, s[0].y, s[0].blur, s[0].spread),
            (0.0, 2.0, 4.0, 0.0)
        );
        assert_eq!(s[0].color, Color::rgba(0, 0, 0, 102));
        assert!(s[1].inset);
        assert_eq!(
            (s[1].x, s[1].y, s[1].blur, s[1].spread),
            (1.0, 2.0, 3.0, 4.0)
        );
        assert_eq!(s[2].color, Color::rgb(0, 0, 255));
        let back = computed(&n, None, true);
        assert_eq!(
            back["boxShadow"],
            "0px 2px 4px 0px rgba(0, 0, 0, 0.4), inset 1px 2px 3px 4px #ff0000, 5px 6px 0px 0px #0000ff"
        );
        let mut hidden = n.clone();
        hidden.style.shadows[0].visible = false;
        hidden.style.shadows[2].visible = false;
        assert_eq!(
            computed(&hidden, None, true)["boxShadow"],
            "inset 1px 2px 3px 4px #ff0000"
        );
        apply(
            &mut n,
            &parse_inline("box-shadow: none"),
            &Context::default(),
        );
        assert!(n.style.shadows.is_empty());
        let bad = apply(
            &mut n,
            &parse_inline("box-shadow: 1px"),
            &Context::default(),
        );
        assert_eq!(bad.ignored, vec!["boxShadow".to_string()]);
    }

    #[test]
    fn outline_properties() {
        let mut n = rect();
        apply(
            &mut n,
            &parse_inline("outline: 3px dashed #00ff00; outline-offset: 2px"),
            &Context::default(),
        );
        let o = n.style.outline.unwrap();
        assert_eq!((o.width, o.offset, o.style), (3.0, 2.0, LineStyle::Dashed));
        assert_eq!(o.color, Color::rgb(0, 255, 0));
        // The shorthand no longer touches the border.
        assert!(n.style.stroke.is_none());
        let back = computed(&n, None, true);
        assert_eq!(back["outline"], "3px dashed #00ff00");
        assert_eq!(back["outlineOffset"], "2px");
        apply(
            &mut n,
            &parse_inline("outline-width: 5px; outline-style: dotted; outline-color: red"),
            &Context::default(),
        );
        let o = n.style.outline.unwrap();
        assert_eq!(
            (o.width, o.style, o.color),
            (5.0, LineStyle::Dotted, Color::rgb(255, 0, 0))
        );
        assert_eq!(o.offset, 2.0);
        apply(&mut n, &parse_inline("outline: none"), &Context::default());
        assert!(n.style.outline.is_none());
    }

    #[test]
    fn border_widths_per_side() {
        let mut n = rect();
        apply(
            &mut n,
            &parse_inline(
                "border-width: 1px 2px 3px 4px; border-color: #000; border-style: dashed",
            ),
            &Context::default(),
        );
        assert_eq!(n.style.stroke_sides, Some([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(n.style.stroke_width, 4.0);
        let back = computed(&n, None, true);
        assert_eq!(back["borderTopWidth"], "1px");
        assert_eq!(back["borderLeftWidth"], "4px");
        assert_eq!(back["borderStyle"], "dashed");
        assert!(!back.contains_key("border"));
        apply(
            &mut n,
            &parse_inline("border-width: 2px 6px"),
            &Context::default(),
        );
        assert_eq!(n.style.stroke_sides, Some([2.0, 6.0, 2.0, 6.0]));
        apply(
            &mut n,
            &parse_inline("border-width: 5px"),
            &Context::default(),
        );
        assert_eq!((n.style.stroke_sides, n.style.stroke_width), (None, 5.0));
        apply(
            &mut n,
            &parse_inline("border-bottom-width: 9px; border-top-width: 0"),
            &Context::default(),
        );
        assert_eq!(n.style.stroke_sides, Some([0.0, 5.0, 9.0, 5.0]));
        apply(
            &mut n,
            &parse_inline("border: 1px solid red"),
            &Context::default(),
        );
        assert_eq!((n.style.stroke_sides, n.style.stroke_width), (None, 1.0));
        apply(
            &mut n,
            &parse_inline("border-left: 4px solid blue"),
            &Context::default(),
        );
        assert_eq!(n.style.stroke_sides, Some([1.0, 1.0, 1.0, 4.0]));
        assert_eq!(n.style.stroke, Some(Color::rgb(0, 0, 255)));
    }

    fn other(n: &Node) -> Vec<(&str, &str)> {
        n.style
            .other_css
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    #[test]
    fn unmapped_declarations_are_kept_and_still_reported() {
        let mut n = rect();
        let a = apply(
            &mut n,
            &parse_inline(
                "transform: rotate(5deg); cursor-x: 1; -webkit-text-fill-color: red; min-width: 10px; width: 40px",
            ),
            &Context::default(),
        );
        assert_eq!(
            other(&n),
            vec![
                ("transform", "rotate(5deg)"),
                ("cursorX", "1"),
                ("webkitTextFillColor", "red"),
                ("minWidth", "10px"),
            ]
        );
        assert_eq!(
            a.ignored,
            vec!["transform", "cursorX", "webkitTextFillColor", "minWidth"]
        );
        assert_eq!(n.rect.w, 40.0, "mapped declarations still apply");
        let back = computed(&n, None, true);
        assert_eq!(back["transform"], "rotate(5deg)");
        assert_eq!(back["webkitTextFillColor"], "red");
    }

    #[test]
    fn same_property_replaces_and_none_or_empty_removes() {
        let mut n = rect();
        apply(
            &mut n,
            &parse_inline("transform: rotate(5deg); filter-x: a"),
            &Context::default(),
        );
        let a = apply(
            &mut n,
            &parse_inline("transform: scale(2)"),
            &Context::default(),
        );
        assert_eq!(other(&n), vec![("transform", "scale(2)"), ("filterX", "a")]);
        assert_eq!(a.ignored, vec!["transform"]);
        let a = apply(
            &mut n,
            &parse_inline("transform: none"),
            &Context::default(),
        );
        assert_eq!(other(&n), vec![("filterX", "a")]);
        assert!(
            a.ignored.is_empty(),
            "a removal is not an unsupported style"
        );
        let a = apply(
            &mut n,
            &[("filterX".to_string(), "  ".to_string())],
            &Context::default(),
        );
        assert!(n.style.other_css.is_empty());
        assert!(a.ignored.is_empty());
        // Removing what was never stored stays unsupported.
        let a = apply(
            &mut n,
            &parse_inline("transform: none"),
            &Context::default(),
        );
        assert_eq!(a.ignored, vec!["transform"]);
    }

    #[test]
    fn layout_only_properties_are_not_kept() {
        let mut n = rect(); // not a frame, not text
        let a = apply(
            &mut n,
            &parse_inline(
                "display: flex; position: absolute; flex-direction: row; gap: 4px; padding: 4px; font-weight: 700; color: red; align-items: center; justify-content: center; overflow: hidden",
            ),
            &Context::default(),
        );
        assert!(n.style.other_css.is_empty(), "{:?}", n.style.other_css);
        let _ = a;
    }

    #[test]
    fn bad_values_of_mapped_properties_are_reported_not_kept() {
        let mut n = rect();
        let a = apply(
            &mut n,
            &parse_inline("box-shadow: nonsense"),
            &Context::default(),
        );
        assert_eq!(a.ignored, vec!["boxShadow"]);
        assert!(n.style.other_css.is_empty());
    }

    #[test]
    fn svg_passes_through_only_presentation_attributes() {
        let o = |k: &str, v: &str| (k.to_string(), v.to_string());
        let attrs = svg_attrs(&[
            o("pointerEvents", "none"),
            o("strokeLinecap", "round"),
            o("transform", "rotate(5deg)"),
            o("cursor", "url(http://x/y.cur)"),
            o("markerEnd", "a\"b"),
        ]);
        assert_eq!(
            attrs,
            " pointer-events=\"none\" stroke-linecap=\"round\" marker-end=\"a&quot;b\""
        );
        assert_eq!(kebab("webkitTextStroke"), "-webkit-text-stroke");
        assert_eq!(kebab("WebkitTextStroke"), "-webkit-text-stroke");
        assert_eq!(kebab("minWidth"), "min-width");
    }
}
