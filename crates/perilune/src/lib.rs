//! Perilune: HTTP, close to the metal.
//!
//! A `no_std`, no-alloc HTTP/1.1 server for ESP32 microcontrollers on Embassy.
//!
//! ```
//! use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
//! use perilune::{Path, Reply, Req, State, StatusCode, Text, routes};
//!
//! struct App { led: AtomicBool }
//! static APP: App = App { led: AtomicBool::new(false) };
//!
//! fn index(_: Req<'_, App>) -> Reply { Reply::html("<h1>Perilune</h1>") }
//!
//! async fn led(State(app): State<App>) -> Text<bool> {
//!     Text(app.led.load(Relaxed))
//! }
//! async fn set_led(State(app): State<App>, Path(on): Path<bool>) -> StatusCode {
//!     app.led.store(on, Relaxed);
//!     StatusCode::NO_CONTENT
//! }
//!
//! routes! {
//!     static ROUTES: App = {
//!         GET "/" => sync index,
//!         GET "/led" => led,
//!         PUT "/led/{on}" => set_led,
//!     };
//! }
//! ```
//!
//! Serve the table from an Embassy task with `Server::serve`, or from a test
//! with `host::serve`. See the repository's `examples/` for firmware.
#![no_std]

pub use perilune_core::*;
#[cfg(feature = "embassy")]
pub use perilune_embassy::{Buffers, Config, Server, SocketTransport, Timeouts};

/// Compiles and runs the examples of the guides.
#[cfg(doctest)]
mod guides {
    #[doc = include_str!("../../../docs/guides/routing.md")]
    struct Routing;
    #[doc = include_str!("../../../docs/guides/json.md")]
    struct Json;
}
