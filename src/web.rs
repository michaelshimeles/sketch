//! Browser entry point for the `wasm32` build.
//!
//! Mirrors native's [`crate::app::run`]: builds the event loop, creates `App`, and runs
//! it, just through winit's non-blocking web `spawn_app` instead of the blocking native
//! `run_app`, since a browser tab can't block its own thread the way `app::run` does.
//!
//! There's no project storage or MCP server wired up for web yet (see the native-only
//! cfg gates throughout `app.rs` and `project/mod.rs`), so this always opens the demo
//! board rather than taking a project path.

use crate::app::{App, Start, UserEvent};
use crate::project::Store;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Info).ok();

    let event_loop = winit::event_loop::EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("cannot create the event loop");

    // Bypasses Store::open's std::fs::create_dir_all, which wasm32 has no filesystem
    // for; there's no project storage on web yet, so nothing else reads this root.
    let store = Store {
        root: Store::default_root(),
    };
    let app = App::new(Start::Scratch(Box::new(crate::demo::showcase())), store);

    use winit::platform::web::EventLoopExtWebSys;
    event_loop.spawn_app(app);
}
