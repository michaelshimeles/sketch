//! The projects home screen: a recents grid with thumbnails, plus the trash.

use crate::project::{Entry, HomeLocation, HomeOrganization, TrashEntry};
use crate::theme::{self, Icon};
use egui::{Color32, RichText, Ui};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub enum HomeAction {
    New,
    Import,
    Open(PathBuf),
    Rename(PathBuf, String),
    Duplicate(PathBuf),
    Trash(PathBuf),
    Restore(PathBuf),
    DeleteForever(PathBuf),
    EmptyTrash,
    TogglePin(String),
    NewDraft,
    CreateFolder(String),
    MoveProject(String, Option<String>),
    ToggleResource(String),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum HomeSection {
    #[default]
    Recents,
    Drafts,
    Folders,
    Resources,
    Trash,
}

impl HomeSection {
    fn title(self) -> &'static str {
        match self {
            Self::Recents => "Recents",
            Self::Drafts => "Drafts",
            Self::Folders => "Folders",
            Self::Resources => "Resources",
            Self::Trash => "Trash",
        }
    }
}

#[derive(Default)]
pub struct HomeView {
    pub entries: Vec<Entry>,
    pub trash: Vec<TrashEntry>,
    pub section: HomeSection,
    organization: HomeOrganization,
    folder: Option<String>,
    new_folder: Option<String>,
    pub renaming: Option<(PathBuf, String)>,
    /// Requests for the app, drained after each frame.
    pub actions: Vec<HomeAction>,
    /// "Now" for relative timestamps (unix ms); fixed in screenshots.
    pub now_ms: u64,
    pins: Vec<String>,
    search: String,
    sort_by_name: bool,
    thumbs: HashMap<PathBuf, (Option<SystemTime>, egui::TextureHandle)>,
}

const CARD_W: f32 = 232.0;
const THUMB_H: f32 = 148.0;

impl HomeView {
    /// Re-read the project list and trash from the store (keeps cached thumbnails).
    pub fn refresh(&mut self, store: &crate::project::Store, now_ms: u64) {
        self.entries = store.list();
        self.organization = store.home_organization().unwrap_or_default();
        self.pins = store.home_pins().unwrap_or_default();
        self.trash = store.list_trash();
        self.now_ms = now_ms;
    }

    pub fn load(store: &crate::project::Store, now_ms: u64) -> HomeView {
        let mut hv = HomeView::default();
        hv.refresh(store, now_ms);
        hv
    }

    fn thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let Some((t, h)) = self.thumbs.get(path)
            && *t == mtime
        {
            return Some(h.clone());
        }
        let img = image::open(path).ok()?.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
        let h = ctx.load_texture(path.to_string_lossy(), ci, egui::TextureOptions::LINEAR);
        self.thumbs.insert(path.to_path_buf(), (mtime, h.clone()));
        Some(h)
    }
}

/// "Edited 5 minutes ago" style relative time.
pub fn relative_time(then_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(then_ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => plural(s / 60, "minute"),
        3600..=86_399 => plural(s / 3600, "hour"),
        86_400..=2_591_999 => plural(s / 86_400, "day"),
        _ => plural(s / 2_592_000, "month"),
    }
}

fn plural(n: u64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

pub fn draw(
    ui: &mut Ui,
    hv: &mut HomeView,
    translucent: bool,
    options: &mut crate::options::Options,
    options_dirty: &mut bool,
) {
    let p = theme::pal(ui);
    egui::Panel::left("home-sidebar")
        .resizable(false)
        .exact_size(200.0)
        .frame(
            egui::Frame::NONE
                .fill(if translucent {
                    Color32::TRANSPARENT
                } else {
                    p.sidebar
                })
                .inner_margin(egui::Margin::same(theme::SIDEBAR_INSET)),
        )
        .show(ui, |ui| {
            ui.add_space(theme::SECTION_GAP);
            use HomeSection::*;
            let groups: [(&str, &[(HomeSection, Icon)]); 3] = [
                (
                    "Projects",
                    &[
                        (Recents, Icon::Grid),
                        (Drafts, Icon::Page),
                        (Folders, Icon::Folder),
                    ],
                ),
                ("Library", &[(Resources, Icon::Library)]),
                ("", &[(Trash, Icon::Trash)]),
            ];
            for (index, (heading, sections)) in groups.into_iter().enumerate() {
                if index > 0 {
                    ui.add_space(theme::SECTION_GAP);
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 1.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().hline(
                        rect.x_range(),
                        rect.center().y,
                        egui::Stroke::new(1.0, p.separator),
                    );
                    ui.add_space(theme::SECTION_GAP);
                }
                if !heading.is_empty() {
                    ui.label(
                        RichText::new(heading)
                            .font(theme::semibold(theme::SECONDARY))
                            .color(p.secondary),
                    );
                }
                for &(section, icon) in sections {
                    let count = hv.trash.len();
                    let badge = (section == Trash && count > 0).then(|| count.to_string());
                    if sidebar_item(ui, icon, section.title(), badge, hv.section == section) {
                        hv.section = section;
                        hv.folder = None;
                        hv.new_folder = None;
                        hv.search.clear();
                    }
                }
            }
        });
    egui::Panel::top("home-toolbar")
        .exact_size(theme::TOOLBAR_H + 8.0)
        .frame(
            egui::Frame::NONE
                .fill(p.window)
                .inner_margin(egui::Margin::symmetric(20, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new(hv.folder.as_deref().unwrap_or(hv.section.title()))
                        .font(theme::semibold(theme::DOCUMENT_TITLE)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    super::theme_button(ui, options, options_dirty);
                    if hv.section == HomeSection::Trash {
                        if ui
                            .add_enabled(!hv.trash.is_empty(), egui::Button::new("Empty Trash"))
                            .clicked()
                        {
                            hv.actions.push(HomeAction::EmptyTrash);
                        }
                    } else if hv.section == HomeSection::Folders {
                        if ui.button("New Folder").clicked() {
                            hv.new_folder = Some(String::new());
                        }
                        if hv.folder.is_some() && ui.button("All Folders").clicked() {
                            hv.folder = None;
                            hv.search.clear();
                        }
                    } else if hv.section != HomeSection::Resources {
                        let draft = hv.section == HomeSection::Drafts;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if draft { "New Draft" } else { "New Project" })
                                        .color(p.primary_text),
                                )
                                .fill(p.primary),
                            )
                            .clicked()
                        {
                            hv.actions.push(if draft {
                                HomeAction::NewDraft
                            } else {
                                HomeAction::New
                            });
                        }
                        if !draft && ui.button("Import…").clicked() {
                            hv.actions.push(HomeAction::Import);
                        }
                    }
                });
            });
            let r = ui.max_rect();
            ui.painter().hline(
                r.x_range(),
                r.bottom() - 0.5,
                egui::Stroke::new(1.0, p.separator),
            );
        });
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(p.window).inner_margin(20))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    if hv.section == HomeSection::Trash {
                        trash_grid(ui, hv);
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = theme::ICON_GAP;
                            let search_width = (ui.available_width() - 110.0).clamp(60.0, 220.0);
                            ui.allocate_ui(egui::vec2(search_width, theme::CONTROL_HEIGHT), |ui| {
                                super::workspace::search_field(
                                    ui,
                                    &mut hv.search,
                                    "Search projects",
                                );
                            });
                            let sort = if hv.sort_by_name {
                                "Name"
                            } else {
                                "Last edited"
                            };
                            let sort = ui.add(
                                super::workspace::disclosure_button(ui, RichText::new(sort))
                                    .min_size(egui::vec2(0.0, theme::CONTROL_HEIGHT)),
                            );
                            egui::Popup::menu(&sort).show(|ui| {
                                for (by_name, label) in [(false, "Last edited"), (true, "Name")] {
                                    if ui
                                        .selectable_value(&mut hv.sort_by_name, by_name, label)
                                        .clicked()
                                    {
                                        ui.close();
                                    }
                                }
                            });
                        });
                        ui.add_space(theme::SECTION_GAP);
                        if hv.section == HomeSection::Folders
                            && (hv.folder.is_none() || hv.new_folder.is_some())
                        {
                            folder_list(ui, hv);
                        }
                        if hv.section != HomeSection::Folders || hv.folder.is_some() {
                            recents_grid(ui, hv);
                        }
                    }
                });
        });
}

fn sidebar_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    badge: Option<String>,
    selected: bool,
) -> bool {
    let p = theme::pal(ui);
    let (row, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), theme::COMPACT_ROW_HEIGHT),
        egui::Sense::click(),
    );
    if selected {
        ui.painter().rect_filled(row, theme::ROW_RADIUS, p.selected);
    } else if resp.hovered() {
        ui.painter().rect_filled(row, theme::ROW_RADIUS, p.hover);
    }
    let ir = egui::Rect::from_center_size(
        egui::pos2(row.left() + 16.0, row.center().y),
        egui::Vec2::splat(theme::ROW_GLYPH),
    );
    theme::paint_icon(ui.painter(), ir, icon, p.icon_muted);
    ui.painter().text(
        egui::pos2(row.left() + 32.0, row.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme::BODY),
        p.text,
    );
    if let Some(b) = badge {
        ui.painter().text(
            egui::pos2(row.right() - 8.0, row.center().y),
            egui::Align2::RIGHT_CENTER,
            b,
            egui::FontId::proportional(theme::SECONDARY),
            p.secondary,
        );
    }
    resp.clicked()
}

fn columns(ui: &Ui) -> usize {
    ((ui.available_width() + 20.0) / (CARD_W + 20.0))
        .floor()
        .max(1.0) as usize
}

fn folder_list(ui: &mut Ui, hv: &mut HomeView) {
    if let Some(name) = &mut hv.new_folder {
        let mut action = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text("Folder name")
                    .desired_width(150.0),
            );
            let name = name.trim();
            let valid = !name.is_empty()
                && !hv
                    .organization
                    .folders
                    .iter()
                    .any(|folder| folder.eq_ignore_ascii_case(name));
            let create = ui.add_enabled(valid, egui::Button::new("Create"));
            if valid
                && (create.clicked()
                    || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            {
                hv.actions.push(HomeAction::CreateFolder(name.to_owned()));
                action = Some(());
            }
            if ui.button("Cancel").clicked() {
                action = Some(());
            }
        });
        if action.is_some() {
            hv.new_folder = None;
        }
    }
    if hv.folder.is_some() {
        return;
    }
    let query = hv.search.trim().to_lowercase();
    for folder in &hv.organization.folders {
        if folder.to_lowercase().contains(&query)
            && sidebar_item(ui, Icon::Folder, folder, None, false)
        {
            hv.folder = Some(folder.clone());
            hv.search.clear();
            break;
        }
    }
    if hv.organization.folders.is_empty() && hv.new_folder.is_none() {
        ui.label("No folders yet");
    }
}

fn recents_grid(ui: &mut Ui, hv: &mut HomeView) {
    let p = theme::pal(ui);
    if hv.entries.is_empty() && hv.section == HomeSection::Recents {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No projects yet").font(theme::semibold(theme::DOCUMENT_TITLE)));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Projects are folders in your Documents, saved as you work.")
                    .color(p.secondary),
            );
            ui.add_space(theme::SECTION_GAP);
            if ui
                .add(
                    egui::Button::new(RichText::new("New Project").color(p.primary_text))
                        .fill(p.primary),
                )
                .clicked()
            {
                hv.actions.push(HomeAction::New);
            }
        });
        return;
    }
    let query = hv.search.trim().to_lowercase();
    let mut entries: Vec<_> = hv
        .entries
        .iter()
        .filter(|e| {
            let id = &e.manifest.id;
            let location = hv.organization.locations.get(id);
            let in_section = match hv.section {
                HomeSection::Recents => location != Some(&HomeLocation::Draft),
                HomeSection::Drafts => location == Some(&HomeLocation::Draft),
                HomeSection::Folders => matches!(location, Some(HomeLocation::Folder(name)) if Some(name) == hv.folder.as_ref()),
                HomeSection::Resources => hv.organization.resources.contains(id) && location != Some(&HomeLocation::Draft),
                HomeSection::Trash => false,
            };
            in_section && e.manifest.name.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();
    if entries.is_empty() {
        ui.label(if !query.is_empty() {
            "No matching projects"
        } else {
            match hv.section {
                HomeSection::Drafts => "No drafts yet",
                HomeSection::Resources => "No resources yet. Add a project from its menu.",
                _ => "No projects here yet",
            }
        });
        return;
    }
    if hv.sort_by_name {
        entries.sort_by_cached_key(|e| e.manifest.name.to_lowercase());
    }
    if hv.section != HomeSection::Recents {
        project_grid(ui, hv, &entries);
        return;
    }
    let (pinned, recent): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|e| hv.pins.contains(&e.manifest.id));
    if !pinned.is_empty() {
        ui.strong("Pinned");
        project_grid(ui, hv, &pinned);
        if !recent.is_empty() {
            ui.strong("Projects");
        }
    }
    project_grid(ui, hv, &recent);
}

fn project_grid(ui: &mut Ui, hv: &mut HomeView, entries: &[Entry]) {
    let cols = columns(ui);
    for row in entries.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for e in row {
                project_card(ui, hv, e);
            }
        });
        ui.add_space(16.0);
    }
}

fn card_frame(
    ui: &mut Ui,
    hv: &mut HomeView,
    thumb: Option<&Path>,
    id: egui::Id,
) -> egui::Response {
    let p = theme::pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(CARD_W, THUMB_H), egui::Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    painter.rect_filled(rect, theme::CARD_RADIUS, p.control);
    if let Some(t) = thumb.and_then(|t| hv.thumb(ui.ctx(), t)) {
        // Fit the thumbnail inside the card, centered.
        let [tw, th] = t.size();
        let s = ((rect.width() - 16.0) / tw as f32)
            .min((rect.height() - 16.0) / th as f32)
            .min(1.0);
        let r =
            egui::Rect::from_center_size(rect.center(), egui::vec2(tw as f32 * s, th as f32 * s));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        theme::paint_icon(
            ui.painter(),
            egui::Rect::from_center_size(rect.center(), egui::vec2(28.0, 28.0)),
            Icon::Page,
            p.tertiary,
        );
    }
    ui.painter().rect_stroke(
        rect,
        theme::CARD_RADIUS,
        egui::Stroke::new(
            if hovered { 2.0 } else { 1.0 },
            if hovered {
                theme::accent()
            } else {
                p.separator
            },
        ),
        egui::StrokeKind::Inside,
    );
    let _ = id;
    resp
}

fn project_card(ui: &mut Ui, hv: &mut HomeView, e: &Entry) {
    let p = theme::pal(ui);
    ui.vertical(|ui| {
        ui.set_width(CARD_W);
        ui.spacing_mut().item_spacing.y = 2.0;
        let id = egui::Id::new(("card", &e.dir));
        let resp = card_frame(ui, hv, e.thumbnail.as_deref(), id);
        if resp.double_clicked() {
            hv.actions.push(HomeAction::Open(e.dir.clone()));
        }
        resp.context_menu(|ui| card_menu(ui, hv, e));
        ui.add_space(6.0);
        let renaming = hv.renaming.as_ref().is_some_and(|(d, _)| *d == e.dir);
        if renaming {
            let (_, name) = hv.renaming.as_mut().unwrap();
            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let r = ui.add(egui::TextEdit::singleline(name).desired_width(CARD_W));
            if let Some(confirmed) = super::finish_rename(ui, &r, escape) {
                let (dir, name) = hv.renaming.take().unwrap();
                if confirmed && !name.trim().is_empty() && name.trim() != e.manifest.name {
                    hv.actions.push(HomeAction::Rename(dir, name));
                }
            }
        } else {
            ui.horizontal(|ui| {
                let name = ui.add(
                    egui::Label::new(
                        RichText::new(&e.manifest.name).font(theme::semibold(theme::BODY)),
                    )
                    .truncate()
                    .sense(egui::Sense::click()),
                );
                if name.double_clicked() {
                    hv.renaming = Some((e.dir.clone(), e.manifest.name.clone()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let more =
                        theme::icon_button(ui, Icon::More, 20.0, false).on_hover_text("More");
                    egui::Popup::menu(&more).show(|ui| card_menu(ui, hv, e));
                });
            });
        }
        let pages = e.manifest.pages.len();
        ui.label(
            RichText::new(format!(
                "Edited {} · {} page{}",
                relative_time(e.manifest.modified, hv.now_ms),
                pages,
                if pages == 1 { "" } else { "s" }
            ))
            .size(theme::SECONDARY)
            .color(p.secondary),
        );
    });
}

fn card_menu(ui: &mut Ui, hv: &mut HomeView, e: &Entry) {
    if ui.button("Open").clicked() {
        hv.actions.push(HomeAction::Open(e.dir.clone()));
        ui.close();
    }
    let pin_label = if hv.pins.contains(&e.manifest.id) {
        "Unpin"
    } else {
        "Pin"
    };
    if ui.button(pin_label).clicked() {
        hv.actions
            .push(HomeAction::TogglePin(e.manifest.id.clone()));
        ui.close();
    }
    let draft = hv.organization.locations.get(&e.manifest.id) == Some(&HomeLocation::Draft);
    ui.menu_button("Move to", |ui| {
        if ui.button("Drafts").clicked() {
            hv.actions
                .push(HomeAction::MoveProject(e.manifest.id.clone(), None));
            ui.close();
        }
        for folder in &hv.organization.folders {
            if ui.button(folder).clicked() {
                hv.actions.push(HomeAction::MoveProject(
                    e.manifest.id.clone(),
                    Some(folder.clone()),
                ));
                ui.close();
            }
        }
    });
    if !draft {
        let label = if hv.organization.resources.contains(&e.manifest.id) {
            "Remove from Resources"
        } else {
            "Add to Resources"
        };
        if ui.button(label).clicked() {
            hv.actions
                .push(HomeAction::ToggleResource(e.manifest.id.clone()));
            ui.close();
        }
    }
    if ui.button("Rename").clicked() {
        hv.renaming = Some((e.dir.clone(), e.manifest.name.clone()));
        ui.close();
    }
    if ui.button("Duplicate").clicked() {
        hv.actions.push(HomeAction::Duplicate(e.dir.clone()));
        ui.close();
    }
    ui.separator();
    if ui.button("Move to Trash").clicked() {
        hv.actions.push(HomeAction::Trash(e.dir.clone()));
        ui.close();
    }
}

fn trash_grid(ui: &mut Ui, hv: &mut HomeView) {
    let p = theme::pal(ui);
    if hv.trash.is_empty() {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Trash is empty").font(theme::semibold(theme::DOCUMENT_TITLE)));
            ui.label(
                RichText::new("Deleted projects stay here until you empty the trash.")
                    .color(p.secondary),
            );
        });
        return;
    }
    let cols = columns(ui);
    let entries = hv.trash.clone();
    for row in entries.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for e in row {
                ui.vertical(|ui| {
                    ui.set_width(CARD_W);
                    let thumb = e.dir.join(crate::project::THUMBNAIL);
                    let thumb = thumb.is_file().then_some(thumb);
                    let resp = card_frame(ui, hv, thumb.as_deref(), egui::Id::new(&e.dir));
                    resp.context_menu(|ui| {
                        if ui.button("Restore").clicked() {
                            hv.actions.push(HomeAction::Restore(e.dir.clone()));
                            ui.close();
                        }
                        if ui.button("Delete Permanently").clicked() {
                            hv.actions.push(HomeAction::DeleteForever(e.dir.clone()));
                            ui.close();
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&e.manifest.name).font(theme::semibold(theme::BODY)),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::icon_button(ui, Icon::Restore, 20.0, false)
                                .on_hover_text("Restore")
                                .clicked()
                            {
                                hv.actions.push(HomeAction::Restore(e.dir.clone()));
                            }
                        });
                    });
                    ui.label(
                        RichText::new(format!("Deleted {}", relative_time(e.deleted, hv.now_ms)))
                            .size(theme::SECONDARY)
                            .color(p.secondary),
                    );
                });
            }
        });
        ui.add_space(16.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times() {
        let now = 10_000_000_000;
        assert_eq!(relative_time(now - 5_000, now), "just now");
        assert_eq!(relative_time(now - 60_000, now), "1 minute ago");
        assert_eq!(relative_time(now - 3 * 3_600_000, now), "3 hours ago");
        assert_eq!(relative_time(now - 2 * 86_400_000, now), "2 days ago");
        assert_eq!(relative_time(now + 1, now), "just now");
    }
}
