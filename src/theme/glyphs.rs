//! Sketch’s editing glyphs and navigation icons from @hugeicons/core-free-icons 4.4.0.

use super::Icon;
use egui::{Color32, ColorImage, Id, Painter, Rect, TextureHandle, TextureOptions, pos2, vec2};
use resvg::tiny_skia::{Pixmap, Transform};

macro_rules! hugeicon {
    ($name:literal) => {
        include_str!(concat!("../../assets/icons/hugeicons/", $name, ".svg"))
    };
}

fn svg(icon: Icon) -> Option<&'static str> {
    Some(match icon {
        Icon::Dashboard => hugeicon!("dashboard"),
        Icon::Page => hugeicon!("page"),
        Icon::Pen => hugeicon!("pen"),
        Icon::Text => hugeicon!("text"),
        Icon::Comment => hugeicon!("comment"),
        Icon::Search => hugeicon!("search"),
        Icon::Folder => hugeicon!("folder"),
        Icon::Play => hugeicon!("play"),
        Icon::More => hugeicon!("more"),
        Icon::Image => hugeicon!("image"),
        Icon::Lock => hugeicon!("lock"),
        Icon::LockOpen => hugeicon!("lock-open"),
        Icon::Send => hugeicon!("send"),
        Icon::Hand => hugeicon!("hand"),
        Icon::Frame => hugeicon!("frame"),
        Icon::Rect => hugeicon!("rectangle"),
        Icon::Group => hugeicon!("group"),
        Icon::Sidebar => hugeicon!("sidebar"),
        Icon::SidebarRight => hugeicon!("sidebar-right"),
        Icon::Ellipse => hugeicon!("ellipse"),
        Icon::Line => hugeicon!("line"),
        Icon::Divider => hugeicon!("minus"),
        Icon::VectorPath => hugeicon!("path"),
        Icon::LayoutRow => hugeicon!("row"),
        Icon::LayoutColumn => hugeicon!("column"),
        Icon::Section => hugeicon!("section"),
        Icon::Diamond => hugeicon!("diamond"),
        Icon::Polygon => hugeicon!("polygon"),
        Icon::Star => hugeicon!("star"),
        Icon::Arrow => hugeicon!("arrow"),
        Icon::Connector => hugeicon!("connector"),
        Icon::Sticky => hugeicon!("sticky"),
        Icon::Ink => hugeicon!("ink"),
        Icon::Pointer => hugeicon!("pointer"),
        Icon::Pencil => hugeicon!("pencil"),
        Icon::Eraser => hugeicon!("eraser"),
        Icon::ImageAi => hugeicon!("image-ai"),
        Icon::Eye => hugeicon!("eye"),
        Icon::EyeSlash => hugeicon!("eye-slash"),
        Icon::ChevronUp => hugeicon!("chevron-up"),
        Icon::ChevronDown => hugeicon!("chevron-down"),
        Icon::ChevronRight => hugeicon!("chevron-right"),
        Icon::Plus => hugeicon!("plus"),
        Icon::Minus => hugeicon!("minus"),
        Icon::Attach => hugeicon!("attach"),
        Icon::Check => hugeicon!("check"),
        Icon::Close => hugeicon!("close"),
        Icon::Question => hugeicon!("question"),
        Icon::Component => hugeicon!("component"),
        Icon::Laser => hugeicon!("laser"),
        Icon::Export => hugeicon!("export"),
        Icon::Share => hugeicon!("share"),
        _ => return None,
    })
}

pub(crate) fn image(ctx: &egui::Context, icon: Icon, side: f32) -> egui::Image<'static> {
    let svg = svg(icon).expect("workspace button icon");
    let (texture, _) = texture(ctx, icon, side, svg);
    egui::Image::new((texture.id(), vec2(side, side)))
}

pub(super) fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) -> bool {
    let Some(svg) = svg(icon) else { return false };
    if !painter.is_visible() || color == Color32::TRANSPARENT {
        return true;
    }
    let ctx = painter.ctx();
    let scale = ctx.pixels_per_point();
    let (texture, pixels) = texture(ctx, icon, rect.width().min(rect.height()), svg);
    let side = pixels as f32 / scale;
    let origin = rect.center() - vec2(side / 2.0, side / 2.0);
    let origin = pos2(
        (origin.x * scale).round() / scale,
        (origin.y * scale).round() / scale,
    );
    painter.image(
        texture.id(),
        Rect::from_min_size(origin, vec2(side, side)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
    true
}

fn texture(ctx: &egui::Context, icon: Icon, side: f32, svg: &str) -> (TextureHandle, u32) {
    let scale = ctx.pixels_per_point();
    let pixels = (side * scale).round().clamp(1.0, 128.0) as u32;
    let id = Id::new(("workspace-glyph", icon, pixels));
    let cached = ctx.data(|data| data.get_temp::<TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let texture = ctx.load_texture(
            format!("{icon:?} {pixels}px"),
            rasterize(svg, pixels),
            TextureOptions::LINEAR,
        );
        ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    (texture, pixels)
}

fn rasterize(svg: &str, pixels: u32) -> ColorImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("valid bundled glyph");
    let scale = pixels as f32 / tree.size().width();
    let mut pixmap = Pixmap::new(pixels, pixels).expect("small square glyph texture");
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    ColorImage::from_rgba_premultiplied([pixels as usize; 2], pixmap.data())
}
