use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) struct NativeFile {
    path: PathBuf,
}

impl From<PathBuf> for NativeFile {
    fn from(path: PathBuf) -> Self {
        Self { path }
    }
}

impl egui::DroppedFile for NativeFile {
    fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.path).map_err(|err| err.to_string())
    }

    // sketch-rs patch: upstream egui-winit 0.36.2 doesn't cfg-gate this module
    // for wasm32, so it always implements the native `bytes()` method when
    // egui::DroppedFile requires `bytes_async()` on wasm32. Drag-and-drop file
    // reading isn't wired up for the web target yet, so this stub errors.
    // Drop this patch once upstream fixes the cfg gating (tracked: check for
    // an egui-winit release after 0.36.2 that compiles for wasm32 cleanly).
    #[cfg(target_arch = "wasm32")]
    fn bytes_async(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, String>> + '_>> {
        Box::pin(async { Err("drag-and-drop file reading is not yet implemented on web".into()) })
    }
}
