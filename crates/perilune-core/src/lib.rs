//! The part of Perilune that does no I/O of its own: an incremental HTTP/1.1
//! parser, a table router, and a response writer that puts head and body into
//! the TX buffer together.
//!
//! Applications normally depend on the `perilune` crate, which re-exports this
//! one next to the Embassy transport.
//!
//! `unsafe` is confined to one private module, `router::slot`.
#![cfg_attr(not(any(test, feature = "host")), no_std)]

mod extract;
#[cfg(feature = "host")]
pub mod host;
pub mod parse;
#[cfg(feature = "query")]
mod query;
mod reply;
mod request;
mod router;
mod serve;
mod transport;
mod write;

#[cfg(feature = "json")]
pub use extract::Json;
#[cfg(feature = "query")]
pub use extract::Query;
pub use extract::{FromReq, Path, State};
pub use parse::Limits;
pub use reply::{Html, IntoReply, Reply, StatusCode, Text};
pub use request::{Method, Req};
pub use router::{
    ByReq, DEFAULT_SLOT, Handler, MAX_CAPTURES, Route, check_routes, route, route_sync,
};
pub use serve::{Stats, serve_connection};
pub use transport::{IoError, Phase, Transport};
