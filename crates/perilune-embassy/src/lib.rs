//! Runs a Perilune route table on [`embassy_net`].
//!
//! Each worker owns one socket and its buffers. The stack has no accept
//! backlog, so the number of workers is the number of clients that can be
//! connected at once.
#![no_std]

mod transport;

use embassy_net::Stack;
use embassy_net::tcp::{State, TcpSocket};
use embassy_time::{Duration, Timer, with_timeout};
use perilune_core::{Limits, Route, Stats, serve_connection};

pub use transport::SocketTransport;

/// Absolute limits on how long a connection may stay in each phase. Sending
/// data slowly does not extend them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// From the first SYN to the end of the TCP handshake, in silence of the peer.
    pub handshake: Duration,
    /// From accept, or from the first byte of a later request, to the end of the head.
    pub head: Duration,
    /// Between two requests on one connection.
    pub idle: Duration,
    /// From the end of the head to the end of the body.
    pub body: Duration,
    /// From the first to the last commit of a response.
    pub write: Duration,
    /// For the final ACK and the peer's own close.
    pub close: Duration,
}

impl Timeouts {
    /// 3 s handshake, 5 s head, 5 s idle, 10 s body, 10 s write, 1 s close.
    pub const DEFAULT: Self = Self {
        handshake: Duration::from_secs(3),
        head: Duration::from_secs(5),
        idle: Duration::from_secs(5),
        body: Duration::from_secs(10),
        write: Duration::from_secs(10),
        close: Duration::from_secs(1),
    };
}

impl Default for Timeouts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Server settings. They cost no RAM beyond their own size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Config {
    /// Bounds on the size of a request.
    pub limits: Limits,
    /// Bounds on the duration of a connection.
    pub timeouts: Timeouts,
}

impl Config {
    /// [`Limits::DEFAULT`] and [`Timeouts::DEFAULT`].
    pub const DEFAULT: Self = Self { limits: Limits::DEFAULT, timeouts: Timeouts::DEFAULT };
}

/// The buffers of one worker.
///
/// | Parameter | Holds | Suggested |
/// | --- | --- | --- |
/// | `RX` | TCP receive window | 2904 (2 × MSS) |
/// | `TX` | TCP send buffer | 5808 (4 × MSS) |
/// | `REQ` | one request, head and body | 3072 |
/// | `SCRATCH` | one dynamic response body | 1024 |
///
/// The MSS is 1452 with the default MTU of `esp-radio`.
pub struct Buffers<const RX: usize, const TX: usize, const REQ: usize, const SCRATCH: usize> {
    rx: [u8; RX],
    tx: [u8; TX],
    req: [u8; REQ],
    scratch: [u8; SCRATCH],
}

impl<const RX: usize, const TX: usize, const REQ: usize, const SCRATCH: usize>
    Buffers<RX, TX, REQ, SCRATCH>
{
    /// Zeroed buffers. `const`, so they can live in a `static`.
    pub const fn new() -> Self {
        Self { rx: [0; RX], tx: [0; TX], req: [0; REQ], scratch: [0; SCRATCH] }
    }
}

impl<const RX: usize, const TX: usize, const REQ: usize, const SCRATCH: usize> Default
    for Buffers<RX, TX, REQ, SCRATCH>
{
    fn default() -> Self {
        Self::new()
    }
}

/// A route table with its state and settings. Workers share one or build equal ones.
pub struct Server<S: 'static, const N: usize> {
    routes: &'static [Route<S, N>],
    state: &'static S,
    config: Config,
}

impl<S: 'static, const N: usize> Server<S, N> {
    /// Joins routes, state and settings.
    pub const fn new(routes: &'static [Route<S, N>], state: &'static S, config: Config) -> Self {
        Self { routes, state, config }
    }

    /// Accepts and serves connections on `port`, one after another, forever.
    ///
    /// Run several of these at once, each with its own [`Buffers`].
    pub async fn serve<const RX: usize, const TX: usize, const REQ: usize, const SCRATCH: usize>(
        &self,
        stack: Stack<'_>,
        port: u16,
        buffers: &mut Buffers<RX, TX, REQ, SCRATCH>,
    ) -> ! {
        const { assert!(RX > 0 && TX > 0 && REQ > 0, "RX, TX and REQ must not be empty") };
        let Buffers { rx, tx, req, scratch } = buffers;
        let mut socket = TcpSocket::new(stack, rx, tx);
        loop {
            self.serve_one(&mut socket, port, req, scratch).await;
        }
    }

    /// Accepts one connection and serves it to its end. `None` when the
    /// handshake failed.
    pub async fn serve_one(
        &self,
        socket: &mut TcpSocket<'_>,
        port: u16,
        req: &mut [u8],
        scratch: &mut [u8],
    ) -> Option<Stats> {
        // Set before `accept`, or a client that never completes the handshake
        // keeps the socket for good.
        socket.set_timeout(Some(self.config.timeouts.handshake));
        if socket.accept(port).await.is_err() {
            // Port 0, or a socket that is still open. Do not spin on it.
            socket.abort();
            Timer::after_millis(100).await;
            return None;
        }
        // `accept` also returns when the handshake timed out.
        if socket.state() == State::Closed {
            return None;
        }
        let stats = serve_connection(
            &mut SocketTransport::new(socket, self.config.timeouts),
            self.routes,
            self.state,
            &self.config.limits,
            req,
            scratch,
        )
        .await;
        // `accept` discards a reset that is still queued, so let it out first.
        let _ = with_timeout(self.config.timeouts.close, socket.flush()).await;
        Some(stats)
    }
}
