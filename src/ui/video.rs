//! The Video section of the Style panel's export area: a Record / Stop button for the selected
//! layer. The panel calls [`video_section`] below the Export section.

use super::{UiState, title_text};
use crate::editor::Editor;
use crate::io::video;
use egui::Ui;

/// Draw the Video section. With one layer selected, Record starts capturing it at 30 fps; the
/// button then reads Stop with the elapsed time. Where the encoder is missing (anything but
/// macOS) the section stays visible but disabled, with a tooltip saying why.
pub fn video_section(ui: &mut Ui, ed: &mut Editor, st: &mut UiState) {
    ui.label(title_text("Video"));
    let recording = st.video.recording();
    let one_layer = ed.top_selection().len() == 1;
    let enabled = video::SUPPORTED && (recording || one_layer);
    ui.add_enabled_ui(!recording, |ui| {
        ui.horizontal(|ui| {
            for (n, label) in [(1u8, "1x"), (2, "2x")] {
                let on = st.video.scale() == n;
                if ui.selectable_label(on, label).clicked() {
                    st.video.scale = n;
                }
            }
        });
    });
    let text = if recording {
        format!("Stop  {}", video::clock(st.video.elapsed_ms()))
    } else {
        "Record".to_string()
    };
    let resp = ui.add_enabled(
        enabled,
        egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 24.0)),
    );
    let resp = if !video::SUPPORTED {
        resp.on_disabled_hover_text(video::UNSUPPORTED_HINT)
    } else if !enabled {
        resp.on_disabled_hover_text("Select one layer to record")
    } else {
        resp
    };
    if resp.clicked() {
        ed.requests.push(st.video.press());
    }
    if recording {
        // Keep the timer ticking while the canvas is otherwise idle.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
}
