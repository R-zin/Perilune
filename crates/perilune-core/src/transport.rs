//! The boundary between the protocol code and a TCP stack.

/// Why a transport operation ended without doing its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoError {
    /// The peer closed or reset the connection.
    Closed,
    /// The deadline of the current [`Phase`] passed.
    TimedOut,
}

/// What the connection is doing. The transport turns this into an absolute
/// deadline, because a per-operation timeout never fires on a client that
/// sends one byte at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for the first byte of a further request on a kept-alive connection.
    Idle,
    /// Receiving a request head.
    Head,
    /// Receiving the rest of a request body of `len` bytes.
    Body {
        /// Bytes still missing when the phase began.
        len: usize,
    },
    /// The handler is running. No deadline applies to the socket.
    Handler,
    /// Sending `len` bytes of response.
    Write {
        /// Size of the whole response, head included.
        len: usize,
    },
}

/// One accepted connection.
///
/// The closure-shaped methods expose the stack's own ring buffers. They match
/// both smoltcp (`send`/`recv`) and xarxa, so either can sit behind this trait.
#[allow(async_fn_in_trait, reason = "one connection is polled by one task; no Send bound wanted")]
pub trait Transport {
    /// Waits for received data and passes the closure a contiguous, non-empty
    /// slice of it. The closure returns how many bytes it consumed.
    ///
    /// End of stream is [`IoError::Closed`].
    async fn recv_with<R>(&mut self, f: impl FnOnce(&mut [u8]) -> (usize, R))
    -> Result<R, IoError>;

    /// Waits for TX space and passes the closure the largest contiguous,
    /// non-empty free slice. The closure returns how many bytes it filled, and
    /// those bytes become visible to the stack in one step.
    async fn commit_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError>;

    /// Starts a phase and its deadline. The previous phase's deadline ends.
    fn phase(&mut self, _phase: Phase) {}

    /// Closes gracefully: delivers what was committed, then ends the
    /// connection. This is the only place a transport may wait for ACKs.
    async fn close(&mut self);

    /// Resets the connection without waiting.
    fn abort(&mut self);
}
