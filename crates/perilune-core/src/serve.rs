use crate::parse::{Head, HeadParser, Limits};
use crate::reply::{Body, Reply, StatusCode};
use crate::request::{Method, Req};
use crate::router::{Route, Slot, dispatch};
use crate::transport::{IoError, Phase, Transport};
use crate::write::Response;

/// What one connection did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Responses sent, error responses included.
    pub responses: u32,
    /// Responses that needed more than one commit, because they were larger
    /// than the free TX space or the TX ring had wrapped.
    pub split: u32,
}

struct Conn<'t, T> {
    t: &'t mut T,
    stats: Stats,
}

impl<T: Transport> Conn<'_, T> {
    /// Reads once into the free part of `buf`, which must not be empty.
    async fn read(&mut self, buf: &mut [u8], filled: &mut usize) -> Result<(), IoError> {
        let free = &mut buf[*filled..];
        let n = self
            .t
            .recv_with(|rx| {
                let n = rx.len().min(free.len());
                free[..n].copy_from_slice(&rx[..n]);
                (n, n)
            })
            .await?;
        *filled += n;
        Ok(())
    }

    /// Sends a response in as few commits as the TX ring allows: one, unless
    /// it does not fit in the contiguous free space.
    async fn send(&mut self, response: &Response<'_>) -> Result<(), IoError> {
        let total = response.len();
        self.t.phase(Phase::Write { len: total });
        let (mut sent, mut commits) = (0, 0);
        while sent < total {
            let n = self.t.commit_with(|tx| {
                let n = response.fill(sent, tx).0;
                (n, n)
            });
            sent += n.await?;
            commits += 1;
        }
        self.stats.responses += 1;
        self.stats.split += u32::from(commits > 1);
        Ok(())
    }

    async fn refuse(&mut self, status: StatusCode) -> Result<(), IoError> {
        let reply = Reply::status(status);
        self.send(&Response::new(&reply, &[], Method::Get, Some("close"))).await
    }
}

/// Serves requests on one connection until either side ends it, then closes it.
///
/// `buf` holds one request, head and body; `scratch` holds one dynamic response
/// body. The router slot is a local of this future.
///
/// The returned future is not `Send`: run it on the executor that polls it.
pub async fn serve_connection<T: Transport, S: 'static, const N: usize>(
    transport: &mut T,
    routes: &'static [Route<S, N>],
    state: &'static S,
    limits: &Limits,
    buf: &mut [u8],
    scratch: &mut [u8],
) -> Stats {
    let mut conn = Conn { t: transport, stats: Stats::default() };
    let end = match serve(&mut conn, routes, state, limits, buf, scratch).await {
        Ok(Some(status)) => conn.refuse(status).await,
        Ok(None) => Ok(()),
        Err(e) => Err(e),
    };
    match end {
        Ok(()) => conn.t.close().await,
        Err(_) => conn.t.abort(),
    }
    conn.stats
}

/// `Ok` asks for a graceful close, after a refusal if there is a status, and
/// `Err` for a reset. The caller sends the refusal, because each place that
/// awaits a send adds about 400 bytes of flash.
async fn serve<T: Transport, S: 'static, const N: usize>(
    conn: &mut Conn<'_, T>,
    routes: &'static [Route<S, N>],
    state: &'static S,
    limits: &Limits,
    buf: &mut [u8],
    scratch: &mut [u8],
) -> Result<Option<StatusCode>, IoError> {
    if buf.is_empty() {
        // Nothing could ever be read into it.
        return Ok(Some(StatusCode::INTERNAL_SERVER_ERROR));
    }
    let limits = Limits { head_bytes: limits.head_bytes.min(buf.len()), ..*limits };
    let mut slot = Slot::<N>::new();
    // Bytes of `buf` in use. After a request, what is left belongs to the next.
    let mut filled = 0;
    let mut first = true;

    loop {
        let mut parser = HeadParser::new(limits);
        let mut idle = !first && filled == 0;
        first = false;
        conn.t.phase(if idle { Phase::Idle } else { Phase::Head });
        let head: Head = loop {
            match parser.advance(&buf[..filled]) {
                Ok(Some(head)) => break head,
                Ok(None) => {}
                Err(e) => return Ok(Some(e.status())),
            }
            // There is room: the parser fails before `filled` reaches the end.
            match conn.read(buf, &mut filled).await {
                Ok(()) => {}
                Err(IoError::TimedOut) if filled > 0 => {
                    return Ok(Some(StatusCode::REQUEST_TIMEOUT));
                }
                // Nothing was asked, so there is nothing to answer.
                Err(IoError::TimedOut) => return Ok(None),
                Err(IoError::Closed) if filled == 0 => return Ok(None),
                Err(e) => return Err(e),
            }
            if idle {
                idle = false;
                conn.t.phase(Phase::Head);
            }
        };

        let end = head.len + head.content_length;
        if end > buf.len() {
            return Ok(Some(StatusCode::CONTENT_TOO_LARGE));
        }
        if filled < end {
            let len = end - filled;
            if head.expect_continue {
                const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
                conn.t.phase(Phase::Write { len: CONTINUE.len() });
                let mut rest = CONTINUE;
                while !rest.is_empty() {
                    let n = conn.t.commit_with(|tx| {
                        let n = tx.len().min(rest.len());
                        tx[..n].copy_from_slice(&rest[..n]);
                        (n, n)
                    });
                    rest = &rest[n.await?..];
                }
            }
            conn.t.phase(Phase::Body { len });
            while filled < end {
                match conn.read(buf, &mut filled).await {
                    Ok(()) => {}
                    Err(IoError::TimedOut) => {
                        return Ok(Some(StatusCode::REQUEST_TIMEOUT));
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        conn.t.phase(Phase::Handler);
        let mut reply = dispatch(routes, Req::new(&head, buf, state, scratch), &mut slot).await;
        let body = match reply.body {
            Body::Empty => &[],
            Body::Static(bytes) => bytes,
            Body::Scratch(len) => scratch.get(..len).unwrap_or_else(|| {
                reply = Reply::status(StatusCode::INTERNAL_SERVER_ERROR);
                &[]
            }),
        };
        let connection = match (head.keep_alive, head.http11) {
            (false, _) => Some("close"),
            (true, false) => Some("keep-alive"),
            (true, true) => None,
        };
        conn.send(&Response::new(&reply, body, head.method, connection)).await?;
        if !head.keep_alive {
            return Ok(None);
        }
        buf.copy_within(end..filled, 0);
        filled -= end;
    }
}
