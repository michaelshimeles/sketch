//! The Video section of the Style panel's export area: a Record / Stop button for the selected
//! layer. The panel calls [`video_section`] below the Export section.

use super::{UiState, title_text};
use crate::editor::Editor;
use crate::io::video;
use egui::Ui;

/// Draw the Video section. With one layer selected, Record starts capturing it at the chosen rate; the
/// button then reads Stop with the elapsed time. Where the encoder is missing (anything but
/// macOS) the section stays visible but disabled, with a tooltip saying why.
pub fn video_section(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    ui.label(title_text("Video"));
    let recording = st.video.recording();
    let saving = st.video.busy();
    let one_layer = ed.top_selection().len() == 1;
    let enabled = video::SUPPORTED && !saving && (recording || one_layer);
    ui.add_enabled_ui(!recording && !saving, |ui| {
        ui.horizontal(|ui| {
            for (n, label) in [(1u8, "1x"), (2, "2x")] {
                let on = st.video.scale() == n;
                if ui.selectable_label(on, label).clicked() {
                    st.video.scale = n;
                }
            }
        });
        ui.horizontal(|ui| {
            let cur = st.video.fps();
            egui::ComboBox::from_id_salt("video_fps")
                .selected_text(format!("{cur} fps"))
                .show_ui(ui, |ui| {
                    for f in video::FPS_CHOICES {
                        if ui.selectable_label(cur == f, format!("{f} fps")).clicked() {
                            st.video.fps = f;
                        }
                    }
                });
            let cur = st.video.max_ms();
            let cur_label = video::LENGTHS
                .iter()
                .find(|l| l.1 == cur)
                .map_or("", |l| l.0);
            egui::ComboBox::from_id_salt("video_length")
                .selected_text(format!("Up to {cur_label}"))
                .show_ui(ui, |ui| {
                    for (label, ms) in video::LENGTHS {
                        if ui.selectable_label(cur == ms, label).clicked() {
                            st.video.max_ms = ms;
                        }
                    }
                });
        });
    });
    let text = if saving {
        "Saving…".to_string()
    } else if recording {
        format!(
            "Stop  {}  ·  {} temp",
            video::clock(st.video.elapsed_ms()),
            video::size_label(st.video.spool_bytes)
        )
    } else {
        "Record".to_string()
    };
    let resp = ui.add_enabled(
        enabled,
        egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 24.0)),
    );
    let resp = if !video::SUPPORTED {
        resp.on_disabled_hover_text(video::UNSUPPORTED_HINT)
    } else if !enabled && !saving {
        resp.on_disabled_hover_text("Select one layer to record")
    } else {
        resp
    };
    if resp.clicked() {
        ed.requests.push(st.video.press());
    }
    if st.video.offers_save() {
        let resp = ui.add(
            egui::Button::new("Save last recording…")
                .min_size(egui::vec2(ui.available_width(), 24.0)),
        );
        if resp.clicked() {
            ed.requests.push(crate::editor::AppRequest::SaveLastVideo);
        }
    }
    if recording || saving {
        // Keep the timer ticking while the canvas is otherwise idle.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(if saving {
                100
            } else {
                250
            }));
    }
}
