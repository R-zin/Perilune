//! An in-memory transport, so a server runs in `cargo test` without a network.
//!
//! ```
//! use perilune_core::{host, routes, Reply, Req};
//!
//! fn index(_: Req<'_, ()>) -> Reply { Reply::text("hi") }
//! routes! { static ROUTES: () = { GET "/" => sync index, }; }
//!
//! let run = host::serve(ROUTES, &(), b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
//! assert!(run.output.ends_with(b"\r\n\r\nhi"));
//! assert_eq!(run.commits.len(), 1);
//! ```

use std::collections::VecDeque;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::vec::Vec;

use crate::{IoError, Limits, Phase, Route, Stats, Transport, serve_connection};

/// How a scripted connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The server closed gracefully.
    Closed,
    /// The server reset the connection.
    Aborted,
}

/// A connection with scripted input that records what the server does.
///
/// The TX side imitates smoltcp's ring: a commit sees only the contiguous free
/// space, and the ring rewinds to its start when it is empty.
#[derive(Debug)]
pub struct Script {
    /// Reads the server will get, one per call.
    pub input: VecDeque<Vec<u8>>,
    /// Error after the last read. [`IoError::Closed`] by default.
    pub after_input: IoError,
    /// TX ring size.
    pub tx_capacity: usize,
    /// Bytes still unacknowledged when the server starts.
    pub tx_pending: usize,
    /// Read position of the TX ring when the server starts.
    pub tx_read_at: usize,
    /// Whether the peer acknowledges everything before each read.
    pub ack_on_read: bool,
    /// Everything the server sent.
    pub output: Vec<u8>,
    /// Size of each commit.
    pub commits: Vec<usize>,
    /// Phases in the order they began.
    pub phases: Vec<Phase>,
    /// Set when the server ended the connection.
    pub end: Option<End>,
}

impl Script {
    /// A client that sends these chunks, then closes.
    pub fn new<C: Into<Vec<u8>>>(chunks: impl IntoIterator<Item = C>) -> Self {
        Self {
            input: chunks.into_iter().map(Into::into).filter(|c| !c.is_empty()).collect(),
            after_input: IoError::Closed,
            tx_capacity: 5808,
            tx_pending: 0,
            tx_read_at: 0,
            ack_on_read: true,
            output: Vec::new(),
            commits: Vec::new(),
            phases: Vec::new(),
            end: None,
        }
    }

    fn ack_all(&mut self) {
        self.tx_read_at = (self.tx_read_at + self.tx_pending) % self.tx_capacity;
        self.tx_pending = 0;
    }
}

impl Transport for Script {
    async fn recv_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        if self.ack_on_read {
            self.ack_all();
        }
        let chunk = self.input.front_mut().ok_or(self.after_input)?;
        let (n, r) = f(chunk);
        chunk.drain(..n);
        if chunk.is_empty() {
            self.input.pop_front();
        }
        Ok(r)
    }

    async fn commit_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        if self.tx_pending == self.tx_capacity {
            self.ack_all();
        }
        if self.tx_pending == 0 {
            self.tx_read_at = 0;
        }
        let write_at = (self.tx_read_at + self.tx_pending) % self.tx_capacity;
        let free = (self.tx_capacity - self.tx_pending).min(self.tx_capacity - write_at);
        let mut window = vec![0; free];
        let (n, r) = f(&mut window);
        self.output.extend_from_slice(&window[..n]);
        self.tx_pending += n;
        self.commits.push(n);
        Ok(r)
    }

    fn phase(&mut self, phase: Phase) {
        self.phases.push(phase);
    }

    async fn close(&mut self) {
        self.end = Some(End::Closed);
    }

    fn abort(&mut self) {
        self.end = Some(End::Aborted);
    }
}

/// The result of [`serve`].
#[derive(Debug)]
pub struct Run {
    /// Everything the server sent.
    pub output: Vec<u8>,
    /// Size of each commit into the TX ring.
    pub commits: Vec<usize>,
    /// Counters of the connection.
    pub stats: Stats,
    /// How the server ended the connection.
    pub end: End,
}

/// Serves `input` as one connection with default limits, a 3 KiB request buffer
/// and 1 KiB of scratch.
pub fn serve<S: 'static, const N: usize>(
    routes: &'static [Route<S, N>],
    state: &'static S,
    input: &[u8],
) -> Run {
    let mut script = Script::new([input]);
    let stats = run(&mut script, routes, state);
    Run {
        output: script.output,
        commits: script.commits,
        stats,
        end: script.end.expect("the server ends every connection"),
    }
}

/// Like [`serve`], for a [`Script`] you set up yourself.
pub fn run<S: 'static, const N: usize>(
    script: &mut Script,
    routes: &'static [Route<S, N>],
    state: &'static S,
) -> Stats {
    let (mut buf, mut scratch) = ([0; 3072], [0; 1024]);
    block_on(serve_connection(script, routes, state, &Limits::DEFAULT, &mut buf, &mut scratch))
}

/// Runs a future on the current thread.
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(v) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return v;
        }
        std::thread::park();
    }
}
