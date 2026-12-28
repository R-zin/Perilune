use embassy_net::tcp::TcpSocket;
use embassy_time::{Instant, with_deadline, with_timeout};
use perilune_core::{IoError, Phase, Transport};

use crate::Timeouts;

/// An accepted [`TcpSocket`] with a deadline per [`Phase`].
pub struct SocketTransport<'s, 'd> {
    socket: &'s mut TcpSocket<'d>,
    timeouts: Timeouts,
    deadline: Instant,
}

impl<'s, 'd> SocketTransport<'s, 'd> {
    /// Takes over a connected socket and turns Nagle's algorithm off.
    ///
    /// That is safe for the segment count only because Perilune commits head
    /// and body together.
    pub fn new(socket: &'s mut TcpSocket<'d>, timeouts: Timeouts) -> Self {
        socket.set_nagle_enabled(false);
        // Deadlines take over from the stack's timeout, which any segment from
        // the peer would reset.
        socket.set_timeout(None);
        Self { socket, timeouts, deadline: Instant::MAX }
    }
}

fn flatten<R, E>(result: Result<Result<R, E>, embassy_time::TimeoutError>) -> Result<R, IoError> {
    match result {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(_)) => Err(IoError::Closed),
        Err(_) => Err(IoError::TimedOut),
    }
}

impl Transport for SocketTransport<'_, '_> {
    async fn recv_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        flatten(with_deadline(self.deadline, self.socket.read_with(f)).await)
    }

    async fn commit_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        flatten(with_deadline(self.deadline, self.socket.write_with(f)).await)
    }

    fn phase(&mut self, phase: Phase) {
        let t = &self.timeouts;
        self.deadline = match phase {
            Phase::Idle => Instant::now() + t.idle,
            Phase::Head => Instant::now() + t.head,
            Phase::Body { .. } => Instant::now() + t.body,
            Phase::Write { .. } => Instant::now() + t.write,
            Phase::Handler => Instant::MAX,
        };
    }

    async fn close(&mut self) {
        self.socket.close();
        let socket = &mut *self.socket;
        let _ = with_timeout(self.timeouts.close, async {
            // Deliver the response, then wait for the peer to close too. A
            // reset sent earlier can make it discard what it has not read yet.
            if socket.flush().await.is_ok() {
                while let Ok(n) = socket.read_with(|rx| (rx.len(), rx.len())).await
                    && n > 0
                {}
            }
        })
        .await;
        self.abort();
    }

    fn abort(&mut self) {
        self.socket.abort();
    }
}
