//! Native chrome styled with the Rhea preset, Inter and Sketch’s editing glyphs.

use egui::{
    Color32, CornerRadius, FontData, FontFamily, FontId, Pos2, Rect, Shadow, Stroke, Vec2, pos2,
    vec2,
};
use std::sync::Arc;

mod glyphs;
pub(crate) use glyphs::image as icon_image;

pub static INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
pub static INTER_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");

/// Blue for selection outlines, drag indicators, and links.
pub const ACCENT: Color32 = Color32::from_rgb(0x2b, 0x7f, 0xff);

// Corners nest: a surface's radius is its child's radius plus the padding between
// them. Buttons and fields use 4pt, so the segmented track (3pt thumb, 3pt inset)
// uses 6pt, cards inside a sidebar use 8pt, and floating panels (8pt inset around
// 4pt buttons) use 12pt.
pub const CONTROL_RADIUS: u8 = 4;
pub const ROW_RADIUS: u8 = 4;
pub const THUMB_RADIUS: u8 = 3;
pub const TRACK_RADIUS: u8 = 6;
pub const CARD_RADIUS: u8 = 8;
pub const PANEL_RADIUS: u8 = 12;
pub const TAB_INSET: f32 = 2.0;
pub const CONTROL_HEIGHT: f32 = 32.0;
pub const COMPACT_ROW_HEIGHT: f32 = 28.0;
pub const ROW_GAP: f32 = 4.0;
pub const ICON_GAP: f32 = 8.0;
pub const BUTTON_ICON_GAP: f32 = 6.0;
pub const SECTION_GAP: f32 = 8.0;
pub const SIDEBAR_INSET: i8 = 8;
pub const ROW_INSET: f32 = 10.0;
pub const TREE_INDENT: f32 = 16.0;
pub const DISCLOSURE_SLOT: f32 = 16.0;
pub const BUTTON_INSET: i8 = 12;

/// Body text (11pt) and secondary text (10pt) for sidebars, menus and panels, the
/// compact scale design tools use. The top bar keeps larger labels.
pub const BODY: f32 = 11.0;
pub const SECONDARY: f32 = 10.0;
pub const DOCUMENT_TITLE: f32 = 14.0;
pub const CONTROL_LABEL: f32 = 11.0;
pub const TOOLBAR_LABEL: f32 = 12.0;
pub const TOOL_GLYPH: f32 = 16.0;
pub const ROW_GLYPH: f32 = 16.0;
/// Height of the Home screen's header bar.
pub const TOOLBAR_H: f32 = 56.0;
/// Height of the window bar at the top: traffic lights, the Home tab and the project's tab.
pub const WINDOW_BAR_H: f32 = 38.0;
/// Traffic lights: left inset and the height of the bar they are centred in (points).
pub const TRAFFIC_LIGHTS: (f64, f64) = (14.0, WINDOW_BAR_H as f64);
/// Horizontal room the traffic lights need from the window's left edge.
pub const TRAFFIC_LIGHTS_W: f32 = 76.0;

pub const fn accent() -> Color32 {
    ACCENT
}

/// Semantic colors from shadcn preset b27I38BE, converted from OKLCH to sRGB.
#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color32,
    pub sidebar: Color32,
    pub inspector: Color32,
    pub control: Color32,
    pub control_border: Color32,
    pub field: Color32,
    pub text: Color32,
    pub primary: Color32,
    pub primary_text: Color32,
    pub selected: Color32,
    pub focus: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub separator: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub popover: Color32,
    /// Icons: an off-white in dark mode so glyphs read clearly without the glare
    /// of pure white. `icon_muted` is for glyphs beside text (layer types, chevrons).
    pub icon: Color32,
    pub icon_muted: Color32,
}

pub fn palette(dark: bool) -> Palette {
    let primary_text = Color32::from_rgb(0xef, 0xf6, 0xff);
    if dark {
        // Neutral grays: a #1e canvas under #2c chrome, with #38 and #44 for
        // controls and selection. Borders sit between the two surfaces.
        let border = Color32::from_gray(0x3d);
        Palette {
            window: Color32::from_gray(0x1e),
            sidebar: Color32::from_gray(0x2c),
            inspector: Color32::from_gray(0x2c),
            control: Color32::from_gray(0x38),
            control_border: Color32::from_white_alpha(22),
            field: Color32::from_gray(0x24),
            text: Color32::from_gray(0xfa),
            primary: Color32::from_rgb(0x19, 0x3c, 0xb8),
            primary_text,
            selected: Color32::from_gray(0x44),
            focus: Color32::from_gray(0x73),
            secondary: Color32::from_gray(0xa1),
            tertiary: Color32::from_gray(0x89),
            separator: border,
            hover: Color32::from_white_alpha(14),
            pressed: Color32::from_white_alpha(30),
            popover: Color32::from_gray(0x2c),
            icon: Color32::from_gray(0xe6),
            icon_muted: Color32::from_gray(0xb8),
        }
    } else {
        let border = Color32::from_gray(0xe5);
        Palette {
            window: Color32::WHITE,
            sidebar: Color32::from_gray(0xfa),
            inspector: Color32::WHITE,
            control: Color32::from_rgb(0xf4, 0xf4, 0xf5),
            // Darker than the separators: a field's edge must show against white and the
            // #f4 control fill (the separator's #e5 is 1.2:1 against white).
            control_border: Color32::from_gray(0xc8),
            field: Color32::WHITE,
            text: Color32::from_gray(0x0a),
            primary: Color32::from_rgb(0x14, 0x47, 0xe6),
            primary_text,
            selected: Color32::from_gray(0xf5),
            focus: Color32::from_gray(0xa1),
            // 5.3:1 on the #f4 control fill (the old #73 gave 4.3:1).
            secondary: Color32::from_gray(0x66),
            tertiary: Color32::from_gray(0x6b),
            separator: border,
            hover: Color32::from_black_alpha(10),
            pressed: Color32::from_black_alpha(22),
            popover: Color32::WHITE,
            icon: Color32::from_gray(0x3a),
            icon_muted: Color32::from_gray(0x73),
        }
    }
}

pub fn pal(ui: &egui::Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

/// Inter (Regular/Medium/SemiBold) as the proportional family, egui's fonts as fallbacks.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let hinting_target =
        egui::epaint::text::HintingTarget::Smooth(egui::epaint::text::SmoothHinting {
            light: true,
            symmetric_rendering: false,
            ..Default::default()
        });
    for (name, bytes) in [
        ("Inter", INTER_REGULAR),
        ("Inter-Medium", INTER_MEDIUM),
        ("Inter-SemiBold", INTER_SEMIBOLD),
    ] {
        fonts.font_data.insert(
            name.into(),
            Arc::new(
                FontData::from_static(bytes).tweak(egui::epaint::text::FontTweak {
                    hinting_target,
                    ..Default::default()
                }),
            ),
        );
    }
    let fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with = |first: &str| {
        let mut v = vec![first.to_string()];
        v.extend(fallbacks.iter().cloned());
        v
    };
    fonts
        .families
        .insert(FontFamily::Proportional, with("Inter"));
    fonts
        .families
        .insert(FontFamily::Name("medium".into()), with("Inter-Medium"));
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), with("Inter-SemiBold"));
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.push("Inter".into());
    }
    ctx.set_fonts(fonts);
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn style_for(s: &mut egui::Style, dark: bool) {
    use egui::TextStyle as T;
    let p = palette(dark);
    let acc = if dark { ACCENT } else { p.primary };
    s.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    s.text_styles = [
        (T::Small, FontId::proportional(SECONDARY)),
        (T::Body, FontId::proportional(BODY)),
        (T::Button, FontId::proportional(BODY)),
        (T::Heading, semibold(BODY)),
        (T::Monospace, FontId::monospace(BODY)),
    ]
    .into();
    if dark {
        s.animation_time = 0.22;
    }
    s.spacing.item_spacing = vec2(ICON_GAP, ROW_GAP);
    s.spacing.button_padding = vec2(8.0, 4.0);
    s.spacing.interact_size = vec2(COMPACT_ROW_HEIGHT, COMPACT_ROW_HEIGHT);
    s.spacing.menu_margin = egui::Margin::same(4);
    s.spacing.window_margin = egui::Margin::same(12);
    s.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 7.0,
        handle_min_length: 24.0,
        ..egui::style::ScrollStyle::floating()
    };
    s.interaction.selectable_labels = false;

    let v = &mut s.visuals;
    v.override_text_color = None;
    v.weak_text_color = Some(p.secondary);
    v.hyperlink_color = acc;
    v.panel_fill = p.inspector;
    v.window_fill = p.popover;
    v.faint_bg_color = if dark {
        Color32::from_white_alpha(6)
    } else {
        Color32::from_black_alpha(6)
    };
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.window_stroke = Stroke::new(1.0, p.control_border);
    v.window_corner_radius = CornerRadius::same(PANEL_RADIUS);
    v.menu_corner_radius = CornerRadius::same(PANEL_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 110 } else { 40 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 90 } else { 30 }),
    };
    v.selection.bg_fill = p.primary;
    v.selection.stroke = Stroke::new(1.0, p.primary_text);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.indent_has_left_vline = false;
    v.striped = false;
    v.interact_cursor = None;
    v.collapsing_header_frame = false;

    let control_radius = CornerRadius::same(CONTROL_RADIUS);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.inspector;
    w.noninteractive.weak_bg_fill = p.inspector;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.separator);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = control_radius;
    w.inactive.bg_fill = p.control;
    w.inactive.weak_bg_fill = p.control;
    w.inactive.bg_stroke = Stroke::new(1.0, p.control_border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = control_radius;
    w.inactive.expansion = 0.0;
    w.hovered.bg_fill = p.control;
    w.hovered.weak_bg_fill = blend(p.control, p.hover);
    w.hovered.bg_stroke = Stroke::new(1.0, p.control_border);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = control_radius;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = blend(p.control, p.pressed);
    w.active.weak_bg_fill = blend(p.control, p.pressed);
    w.active.bg_stroke = Stroke::new(1.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = control_radius;
    w.active.expansion = 0.0;
    w.open = w.active;
}

/// `over` composited on `base`.
pub fn blend(base: Color32, over: Color32) -> Color32 {
    let a = over.a() as f32 / 255.0;
    let [or, og, ob, _] = over.to_srgba_unmultiplied();
    let mix = |b: u8, o: u8| (b as f32 * (1.0 - a) + o as f32 * a).round() as u8;
    Color32::from_rgb(mix(base.r(), or), mix(base.g(), og), mix(base.b(), ob))
}

/// Fonts plus light and dark styles. egui picks the one matching the system appearance
/// (reported by egui-winit); where the system says nothing, the dark one wins.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.options_mut(|o| o.fallback_theme = egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Light, |s| style_for(s, false));
    ctx.style_mut_of(egui::Theme::Dark, |s| style_for(s, true));
}

pub fn set_preference(ctx: &egui::Context, choice: crate::options::ThemeChoice) {
    use crate::options::ThemeChoice as C;
    ctx.set_theme(match choice {
        C::System => egui::ThemePreference::System,
        C::Light => egui::ThemePreference::Light,
        C::Dark => egui::ThemePreference::Dark,
    });
}

/// Thin line icons in the spirit of SF Symbols, drawn into a square `rect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Dashboard,
    Search,
    Folder,
    Play,
    Send,
    VectorPath,
    LayoutRow,
    LayoutColumn,
    /// A frame that doesn't clip its content, used as a section.
    Section,
    Divider,
    Connector,
    Pointer,
    Hand,
    Frame,
    Rect,
    Ellipse,
    Line,
    Text,
    Pencil,
    Eraser,
    ImageAi,
    Ink,
    Eye,
    EyeSlash,
    Lock,
    LockOpen,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Question,
    Plus,
    Minus,
    Sidebar,
    SidebarRight,
    Export,
    Share,
    Grid,
    Trash,
    More,
    Page,
    Restore,
    Group,
    Pen,
    Polygon,
    Star,
    Component,
    Instance,
    Image,
    AlignLeft,
    AlignHCenter,
    AlignRight,
    AlignTop,
    AlignVCenter,
    AlignBottom,
    DistributeH,
    DistributeV,
    Corners,
    Wrap,
    ArrowRight,
    ArrowDown,
    SpaceBetween,
    Arrow,
    Sticky,
    Diamond,
    Laser,
    Library,
    Sketch,
    Comment,
    Attach,
    Check,
    Close,
    Sun,
    Moon,
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    if glyphs::paint(painter, rect, icon, color) {
        return;
    }
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let u = s / 16.0; // design grid: 16x16
    let pt = |x: f32, y: f32| -> Pos2 { pos2(c.x + (x - 8.0) * u, c.y + (y - 8.0) * u) };
    let w = (1.25 * u).clamp(1.0, 1.6);
    let st = Stroke::new(w, color);
    let line = |pts: &[Pos2]| painter.add(egui::Shape::line(pts.to_vec(), st));
    let closed = |pts: &[Pos2]| painter.add(egui::Shape::closed_line(pts.to_vec(), st));
    match icon {
        Icon::Dashboard
        | Icon::Search
        | Icon::Folder
        | Icon::Play
        | Icon::Send
        | Icon::Frame
        | Icon::Rect
        | Icon::Sidebar
        | Icon::SidebarRight
        | Icon::Group
        | Icon::Hand
        | Icon::Text
        | Icon::Pen
        | Icon::Comment
        | Icon::More
        | Icon::Page
        | Icon::Image
        | Icon::Lock
        | Icon::Ellipse
        | Icon::Line
        | Icon::VectorPath
        | Icon::LayoutRow
        | Icon::LayoutColumn
        | Icon::Section
        | Icon::Divider
        | Icon::Diamond
        | Icon::Polygon
        | Icon::Star
        | Icon::Arrow
        | Icon::Connector
        | Icon::Sticky
        | Icon::Ink
        | Icon::LockOpen
        | Icon::Pointer
        | Icon::Pencil
        | Icon::Eraser
        | Icon::ImageAi
        | Icon::Eye
        | Icon::EyeSlash
        | Icon::ChevronUp
        | Icon::ChevronDown
        | Icon::ChevronRight
        | Icon::Plus
        | Icon::Minus
        | Icon::Attach
        | Icon::Check
        | Icon::Close
        | Icon::Question
        | Icon::Laser
        | Icon::Export
        | Icon::Share
        | Icon::Component => unreachable!("handled by the SVG icon set"),
        Icon::Instance => {
            closed(&[pt(8.0, 1.8), pt(14.2, 8.0), pt(8.0, 14.2), pt(1.8, 8.0)]);
        }
        Icon::AlignLeft | Icon::AlignHCenter | Icon::AlignRight => {
            let x = match icon {
                Icon::AlignLeft => 2.5,
                Icon::AlignHCenter => 8.0,
                _ => 13.5,
            };
            line(&[pt(x, 1.5), pt(x, 14.5)]);
            let bar = |y0: f32, w: f32| {
                let (x0, x1) = match icon {
                    Icon::AlignLeft => (4.0, 4.0 + w),
                    Icon::AlignHCenter => (8.0 - w / 2.0, 8.0 + w / 2.0),
                    _ => (12.0 - w, 12.0),
                };
                painter.rect_filled(
                    Rect::from_min_max(pt(x0, y0), pt(x1, y0 + 3.0)),
                    0.8 * u,
                    color,
                );
            };
            bar(4.0, 8.0);
            bar(9.0, 5.0);
        }
        Icon::AlignTop | Icon::AlignVCenter | Icon::AlignBottom => {
            let y = match icon {
                Icon::AlignTop => 2.5,
                Icon::AlignVCenter => 8.0,
                _ => 13.5,
            };
            line(&[pt(1.5, y), pt(14.5, y)]);
            let bar = |x0: f32, h: f32| {
                let (y0, y1) = match icon {
                    Icon::AlignTop => (4.0, 4.0 + h),
                    Icon::AlignVCenter => (8.0 - h / 2.0, 8.0 + h / 2.0),
                    _ => (12.0 - h, 12.0),
                };
                painter.rect_filled(
                    Rect::from_min_max(pt(x0, y0), pt(x0 + 3.0, y1)),
                    0.8 * u,
                    color,
                );
            };
            bar(4.0, 8.0);
            bar(9.0, 5.0);
        }
        Icon::DistributeH => {
            line(&[pt(2.0, 2.0), pt(2.0, 14.0)]);
            line(&[pt(14.0, 2.0), pt(14.0, 14.0)]);
            painter.rect_filled(
                Rect::from_min_max(pt(6.5, 4.5), pt(9.5, 11.5)),
                0.8 * u,
                color,
            );
        }
        Icon::DistributeV => {
            line(&[pt(2.0, 2.0), pt(14.0, 2.0)]);
            line(&[pt(2.0, 14.0), pt(14.0, 14.0)]);
            painter.rect_filled(
                Rect::from_min_max(pt(4.5, 6.5), pt(11.5, 9.5)),
                0.8 * u,
                color,
            );
        }
        Icon::Corners => {
            for (a, b, c2) in [
                (pt(2.5, 6.0), pt(2.5, 2.5), pt(6.0, 2.5)),
                (pt(10.0, 2.5), pt(13.5, 2.5), pt(13.5, 6.0)),
                (pt(13.5, 10.0), pt(13.5, 13.5), pt(10.0, 13.5)),
                (pt(6.0, 13.5), pt(2.5, 13.5), pt(2.5, 10.0)),
            ] {
                line(&[a, b, c2]);
            }
        }
        Icon::Wrap => {
            line(&[pt(2.0, 4.0), pt(12.0, 4.0)]);
            let mut a = arc(
                pt(12.0, 7.25),
                3.25 * u,
                -std::f32::consts::FRAC_PI_2,
                std::f32::consts::FRAC_PI_2,
                8,
            );
            a.push(pt(5.0, 10.5));
            line(&a);
            line(&[pt(7.0, 8.5), pt(5.0, 10.5), pt(7.0, 12.5)]);
        }
        Icon::ArrowRight => {
            line(&[pt(2.5, 8.0), pt(13.0, 8.0)]);
            line(&[pt(9.5, 4.5), pt(13.0, 8.0), pt(9.5, 11.5)]);
        }
        Icon::ArrowDown => {
            line(&[pt(8.0, 2.5), pt(8.0, 13.0)]);
            line(&[pt(4.5, 9.5), pt(8.0, 13.0), pt(11.5, 9.5)]);
        }
        Icon::SpaceBetween => {
            line(&[pt(1.5, 3.0), pt(1.5, 13.0)]);
            line(&[pt(14.5, 3.0), pt(14.5, 13.0)]);
            line(&[pt(4.0, 8.0), pt(12.0, 8.0)]);
            line(&[pt(6.0, 6.0), pt(4.0, 8.0), pt(6.0, 10.0)]);
            line(&[pt(10.0, 6.0), pt(12.0, 8.0), pt(10.0, 10.0)]);
        }
        Icon::Library => {
            for x in [3.0, 6.5] {
                painter.rect_stroke(
                    Rect::from_min_max(pt(x, 2.5), pt(x + 2.5, 13.5)),
                    0.6 * u,
                    st,
                    egui::StrokeKind::Middle,
                );
            }
            closed(&[pt(10.0, 3.5), pt(12.3, 2.9), pt(14.6, 12.9), pt(12.3, 13.5)]);
        }
        Icon::Sketch => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    pt(2.5 + 11.0 * t, 11.0 - 6.0 * t + 1.2 * (t * 19.0).sin())
                })
                .collect();
            line(&pts);
            line(&[pt(2.5, 13.5), pt(13.5, 13.5)]);
        }
        Icon::Sun => {
            painter.circle_stroke(c, 3.4 * u, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                line(&[c + Vec2::angled(a) * 5.6 * u, c + Vec2::angled(a) * 7.0 * u]);
            }
        }
        Icon::Moon => {
            let mut pts = arc(pt(8.0, 8.0), 6.0 * u, 1.15, 5.13, 14);
            let mut inner = arc(pt(11.0, 8.0), 5.5 * u, 1.67, 4.61, 14);
            inner.reverse();
            pts.extend(inner);
            closed(&pts);
        }
        Icon::Grid => {
            for (x, y) in [(2.5, 2.5), (9.0, 2.5), (2.5, 9.0), (9.0, 9.0)] {
                painter.rect_stroke(
                    Rect::from_min_max(pt(x, y), pt(x + 4.5, y + 4.5)),
                    1.0 * u,
                    st,
                    egui::StrokeKind::Middle,
                );
            }
        }
        Icon::Trash => {
            line(&[pt(2.5, 4.0), pt(13.5, 4.0)]);
            line(&[pt(6.0, 4.0), pt(6.0, 2.3), pt(10.0, 2.3), pt(10.0, 4.0)]);
            closed(&[pt(3.8, 4.0), pt(12.2, 4.0), pt(11.4, 14.0), pt(4.6, 14.0)]);
            line(&[pt(6.6, 6.5), pt(6.9, 11.8)]);
            line(&[pt(9.4, 6.5), pt(9.1, 11.8)]);
        }
        Icon::Restore => {
            let mut a = arc(c, 5.5 * u, -2.6, 2.2, 14);
            a.reverse();
            line(&a);
            let start = c + 5.5 * u * Vec2::angled(-2.6);
            line(&[
                start + vec2(-0.5 * u, -3.0 * u),
                start,
                start + vec2(3.0 * u, 0.3 * u),
            ]);
        }
    }
}

fn arc(c: Pos2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            c + r * Vec2::angled(a)
        })
        .collect()
}

/// A borderless icon button: subtle hover/pressed fill, accent fill when `selected`.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, size: f32, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = pal(ui);
        let enabled = ui.is_enabled();
        let fill = if selected {
            p.primary
        } else if resp.is_pointer_button_down_on() {
            p.pressed
        } else if resp.hovered() && enabled {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CONTROL_RADIUS, fill);
        let color = if selected {
            p.primary_text
        } else if !enabled {
            p.tertiary
        } else if resp.hovered() {
            p.text
        } else {
            p.icon
        };
        let glyph_side = (size * 0.62).min(TOOL_GLYPH);
        let glyph = Rect::from_center_size(rect.center(), Vec2::splat(glyph_side));
        paint_icon(ui.painter(), glyph, icon, color);
    }
    resp
}
