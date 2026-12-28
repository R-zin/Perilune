//! The server on real embassy-net and smoltcp, against a client stack on a
//! simulated wire. Segment counts here are those of smoltcp, not of a radio.

mod common;

use common::{SERVER, Wire, simulate};
use embassy_net::Stack;
use embassy_net::tcp::TcpSocket;
use embassy_time::{Duration, Instant, Timer};
use perilune_core::{Reply, Req, routes};
use perilune_embassy::{Buffers, Config, Server, Timeouts};

fn hello(_: Req<'_, ()>) -> Reply {
    Reply::text("hello")
}
fn asset(_: Req<'_, ()>) -> Reply {
    static BODY: [u8; 3000] = [b'x'; 3000];
    Reply::bytes("text/plain", &BODY)
}

routes! {
    static ROUTES: () = {
        GET "/" => sync hello,
        GET "/asset" => sync asset,
        POST "/" => sync hello,
    };
}

const MS: fn(u64) -> Duration = Duration::from_millis;

const CONFIG: Config = Config {
    timeouts: Timeouts {
        handshake: Duration::from_millis(200),
        head: Duration::from_millis(300),
        idle: Duration::from_millis(400),
        body: Duration::from_millis(300),
        write: Duration::from_millis(500),
        close: Duration::from_millis(100),
    },
    ..Config::DEFAULT
};

/// One worker, so a worker that hangs is a server that is down.
async fn server(stack: Stack<'_>) {
    let mut buffers = Box::new(Buffers::<2904, 5808, 3072, 1024>::new());
    Server::new(ROUTES, &(), CONFIG).serve(stack, 80, &mut buffers).await
}

/// Runs `f` with a connected client socket.
async fn connected<R>(stack: Stack<'_>, f: impl AsyncFnOnce(&mut TcpSocket<'_>) -> R) -> R {
    let (mut rx, mut tx) = (vec![0; 8192], vec![0; 2048]);
    let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
    // smoltcp answers a SYN with a reset while the only worker is busy.
    while socket.connect((SERVER, 80)).await.is_err() {
        socket.abort();
        Timer::after(MS(10)).await;
    }
    f(&mut socket).await
}

async fn send(socket: &mut TcpSocket<'_>, text: &str) {
    assert_eq!(socket.write(text.as_bytes()).await, Ok(text.len()));
}

/// Reads one response with a `Content-Length`.
async fn response(socket: &mut TcpSocket<'_>) -> String {
    let mut text = Vec::new();
    let mut buf = [0; 2048];
    loop {
        let n = socket.read(&mut buf).await.unwrap();
        assert!(n > 0, "closed early");
        text.extend_from_slice(&buf[..n]);
        let so_far = std::str::from_utf8(&text).unwrap();
        if let Some((head, body)) = so_far.split_once("\r\n\r\n") {
            let len = head.split_once("Content-Length: ").unwrap().1;
            let len: usize = len.split("\r\n").next().unwrap().parse().unwrap();
            if body.len() == len {
                return so_far.into();
            }
        }
    }
}

async fn until_closed(socket: &mut TcpSocket<'_>) -> String {
    let mut text = Vec::new();
    let mut buf = [0; 2048];
    while let Ok(n @ 1..) = socket.read(&mut buf).await {
        text.extend_from_slice(&buf[..n]);
    }
    String::from_utf8(text).unwrap()
}

/// The worker is free again and answers.
async fn still_serves(stack: Stack<'_>) {
    connected(stack, async |s| {
        send(s, "GET / HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n").await;
        assert!(until_closed(s).await.ends_with("hello"));
    })
    .await;
}

const GET: &str = "GET / HTTP/1.1\r\nHost: a\r\n\r\n";

#[test]
fn a_small_response_is_one_segment_and_the_connection_stays_open() {
    simulate(server, async |stack: Stack<'_>, wire: Wire| {
        connected(stack, async |s| {
            for _ in 0..5 {
                wire.clear();
                send(s, GET).await;
                let text = response(s).await;
                assert_eq!(wire.sent_by_server(), [text.as_bytes()]);
                assert!(!wire.log().iter().any(|s| s.syn || s.fin || s.rst));
            }
        })
        .await;
    });
}

#[test]
fn the_tail_of_a_response_does_not_wait_for_an_ack() {
    simulate(server, async |stack: Stack<'_>, wire: Wire| {
        connected(stack, async |s| {
            // Warm up, so that the congestion window is not what is measured.
            send(s, GET).await;
            response(s).await;
            wire.clear();
            send(s, "GET /asset HTTP/1.1\r\nHost: a\r\n\r\n").await;
            while wire.log().is_empty() {
                Timer::after(MS(1)).await;
            }
            wire.cut_client(true);
            let text = response(s).await;
            wire.cut_client(false);
            let sizes: Vec<_> = wire.sent_by_server().iter().map(Vec::len).collect();
            assert_eq!(sizes, [1452, 1452, text.len() - 2904]);
        })
        .await;
    });
}

#[test]
fn a_client_that_trickles_its_head_meets_an_absolute_deadline() {
    simulate(server, async |stack: Stack<'_>, _| {
        connected(stack, async |s| {
            let start = Instant::now();
            for b in "GET / HTTP/1.1\r\nHost: abcdefghijklmnopqrstuvwxyz".bytes() {
                if !s.may_send() || s.can_recv() {
                    break;
                }
                let _ = s.write(&[b]).await;
                Timer::after(MS(20)).await;
            }
            assert!(until_closed(s).await.starts_with("HTTP/1.1 408 "));
            let took = start.elapsed();
            assert!(took >= MS(290) && took < MS(700), "{took:?}");
        })
        .await;
        still_serves(stack).await;
    });
}

#[test]
fn a_client_that_trickles_its_body_meets_an_absolute_deadline() {
    simulate(server, async |stack: Stack<'_>, _| {
        connected(stack, async |s| {
            send(s, "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 100\r\n\r\n").await;
            for _ in 0..100 {
                if s.can_recv() {
                    break;
                }
                let _ = s.write(b"x").await;
                Timer::after(MS(20)).await;
            }
            assert!(until_closed(s).await.starts_with("HTTP/1.1 408 "));
        })
        .await;
        still_serves(stack).await;
    });
}

#[test]
fn silent_and_idle_clients_are_closed() {
    simulate(server, async |stack: Stack<'_>, _| {
        connected(stack, async |s| assert_eq!(until_closed(s).await, "")).await;
        connected(stack, async |s| {
            send(s, GET).await;
            assert!(until_closed(s).await.ends_with("hello"));
        })
        .await;
        still_serves(stack).await;
    });
}

#[test]
fn a_half_open_handshake_frees_the_worker() {
    simulate(server, async |stack: Stack<'_>, wire: Wire| {
        let (mut rx, mut tx) = ([0; 512], [0; 512]);
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        let attack = async {
            // Let the SYN pass and lose the final ACK of the handshake.
            while !wire.log().iter().any(|s| s.from_server && s.syn) {
                if wire.log().iter().any(|s| s.syn) {
                    wire.cut_client(true);
                }
                embassy_futures::yield_now().await;
            }
        };
        embassy_futures::join::join(attack, async {
            let _ = socket.connect((SERVER, 80)).await;
        })
        .await;
        drop(socket);
        Timer::after(MS(400)).await;
        wire.cut_client(false);
        still_serves(stack).await;
    });
}

#[test]
fn a_client_that_stops_reading_meets_the_write_deadline() {
    simulate(server, async |stack: Stack<'_>, wire: Wire| {
        let (mut rx, mut tx) = ([0; 1000], [0; 512]);
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.connect((SERVER, 80)).await.unwrap();
        // Three responses are more than the TX buffer and the client's window.
        send(&mut socket, &"GET /asset HTTP/1.1\r\nHost: a\r\n\r\n".repeat(3)).await;
        Timer::after(MS(900)).await;
        assert!(wire.log().iter().any(|s| s.from_server && s.rst));
        drop(socket);
        still_serves(stack).await;
    });
}

#[test]
fn a_refused_upload_still_delivers_the_answer() {
    simulate(server, async |stack: Stack<'_>, _| {
        connected(stack, async |s| {
            send(s, "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 9999\r\n\r\n").await;
            send(s, &"x".repeat(1500)).await;
            assert!(until_closed(s).await.starts_with("HTTP/1.1 413 "));
        })
        .await;
        still_serves(stack).await;
    });
}
