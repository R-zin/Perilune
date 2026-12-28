//! A server with 0, 10, 30 or 60 routes on a transport that never finishes.
//! Generated once; `run.py` builds it and reads `.text` and `.rodata`.
#![no_std]
#![no_main]

use core::future::Future;
use core::hint::black_box;
use core::pin::pin;
#[allow(unused_imports)]
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use core::task::{Context, Waker};

#[allow(unused_imports)]
use perilune_core::{
    IoError, Limits, Path, Reply, Req, State, StatusCode, Text, Transport, routes, serve_connection,
};

#[allow(dead_code, reason = "unused with 0 routes")]
struct App([AtomicU32; 8]);
static APP: App = App([const { AtomicU32::new(0) }; 8]);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

/// Reads and writes memory the compiler knows nothing about.
struct Port;
impl Transport for Port {
    async fn recv_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        let mut data = [0; 64];
        let data = black_box(&mut data[..]);
        if data.is_empty() { Err(IoError::Closed) } else { Ok(f(data).1) }
    }
    async fn commit_with<R>(
        &mut self,
        f: impl FnOnce(&mut [u8]) -> (usize, R),
    ) -> Result<R, IoError> {
        let mut space = [0; 64];
        let r = f(black_box(&mut space[..])).1;
        black_box(&space);
        Ok(r)
    }
    async fn close(&mut self) {}
    fn abort(&mut self) {}
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let (mut buf, mut scratch) = ([0; 512], [0; 128]);
    let mut port = Port;
    let connection =
        serve_connection(&mut port, ROUTES, &APP, &Limits::DEFAULT, &mut buf, &mut scratch);
    let mut connection = pin!(connection);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        let _ = black_box(connection.as_mut().poll(&mut cx));
    }
}

#[cfg(feature = "routes10")]
fn h0(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 0</p>")
}

#[cfg(feature = "routes10")]
async fn h1(State(a): State<App>) -> Text<u32> {
    Text(a.0[1].load(Relaxed) + 1)
}

#[cfg(feature = "routes10")]
async fn h2(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[2].store(v ^ 2, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes10")]
async fn h3(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[3].load(Relaxed))).await;
    a.0[3].store(n + 3, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes10")]
async fn h4(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes10")]
fn h5(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 5</p>")
}

#[cfg(feature = "routes10")]
async fn h6(State(a): State<App>) -> Text<u32> {
    Text(a.0[6].load(Relaxed) + 6)
}

#[cfg(feature = "routes10")]
async fn h7(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[7].store(v ^ 7, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes10")]
fn h8(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 8</p>")
}

#[cfg(feature = "routes10")]
async fn h9(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[1].load(Relaxed))).await;
    a.0[1].store(n + 9, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes30")]
fn h10(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 10</p>")
}

#[cfg(feature = "routes30")]
async fn h11(State(a): State<App>) -> Text<u32> {
    Text(a.0[3].load(Relaxed) + 11)
}

#[cfg(feature = "routes30")]
async fn h12(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[4].store(v ^ 12, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes30")]
async fn h13(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[5].load(Relaxed))).await;
    a.0[5].store(n + 13, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes30")]
async fn h14(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes30")]
fn h15(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 15</p>")
}

#[cfg(feature = "routes30")]
async fn h16(State(a): State<App>) -> Text<u32> {
    Text(a.0[0].load(Relaxed) + 16)
}

#[cfg(feature = "routes30")]
async fn h17(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[1].store(v ^ 17, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes30")]
fn h18(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 18</p>")
}

#[cfg(feature = "routes30")]
async fn h19(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[3].load(Relaxed))).await;
    a.0[3].store(n + 19, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes30")]
fn h20(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 20</p>")
}

#[cfg(feature = "routes30")]
async fn h21(State(a): State<App>) -> Text<u32> {
    Text(a.0[5].load(Relaxed) + 21)
}

#[cfg(feature = "routes30")]
async fn h22(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[6].store(v ^ 22, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes30")]
async fn h23(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[7].load(Relaxed))).await;
    a.0[7].store(n + 23, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes30")]
async fn h24(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes30")]
fn h25(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 25</p>")
}

#[cfg(feature = "routes30")]
async fn h26(State(a): State<App>) -> Text<u32> {
    Text(a.0[2].load(Relaxed) + 26)
}

#[cfg(feature = "routes30")]
async fn h27(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[3].store(v ^ 27, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes30")]
fn h28(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 28</p>")
}

#[cfg(feature = "routes30")]
async fn h29(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[5].load(Relaxed))).await;
    a.0[5].store(n + 29, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
fn h30(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 30</p>")
}

#[cfg(feature = "routes60")]
async fn h31(State(a): State<App>) -> Text<u32> {
    Text(a.0[7].load(Relaxed) + 31)
}

#[cfg(feature = "routes60")]
async fn h32(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[0].store(v ^ 32, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
async fn h33(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[1].load(Relaxed))).await;
    a.0[1].store(n + 33, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
async fn h34(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes60")]
fn h35(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 35</p>")
}

#[cfg(feature = "routes60")]
async fn h36(State(a): State<App>) -> Text<u32> {
    Text(a.0[4].load(Relaxed) + 36)
}

#[cfg(feature = "routes60")]
async fn h37(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[5].store(v ^ 37, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
fn h38(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 38</p>")
}

#[cfg(feature = "routes60")]
async fn h39(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[7].load(Relaxed))).await;
    a.0[7].store(n + 39, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
fn h40(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 40</p>")
}

#[cfg(feature = "routes60")]
async fn h41(State(a): State<App>) -> Text<u32> {
    Text(a.0[1].load(Relaxed) + 41)
}

#[cfg(feature = "routes60")]
async fn h42(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[2].store(v ^ 42, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
async fn h43(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[3].load(Relaxed))).await;
    a.0[3].store(n + 43, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
async fn h44(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes60")]
fn h45(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 45</p>")
}

#[cfg(feature = "routes60")]
async fn h46(State(a): State<App>) -> Text<u32> {
    Text(a.0[6].load(Relaxed) + 46)
}

#[cfg(feature = "routes60")]
async fn h47(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[7].store(v ^ 47, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
fn h48(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 48</p>")
}

#[cfg(feature = "routes60")]
async fn h49(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[1].load(Relaxed))).await;
    a.0[1].store(n + 49, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
fn h50(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 50</p>")
}

#[cfg(feature = "routes60")]
async fn h51(State(a): State<App>) -> Text<u32> {
    Text(a.0[3].load(Relaxed) + 51)
}

#[cfg(feature = "routes60")]
async fn h52(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[4].store(v ^ 52, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
async fn h53(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[5].load(Relaxed))).await;
    a.0[5].store(n + 53, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(feature = "routes60")]
async fn h54(Path(a): Path<u8>, Path(b): Path<u8>) -> Result<Text<u8>, StatusCode> {
    a.checked_add(b).map(Text).ok_or(StatusCode(404))
}

#[cfg(feature = "routes60")]
fn h55(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 55</p>")
}

#[cfg(feature = "routes60")]
async fn h56(State(a): State<App>) -> Text<u32> {
    Text(a.0[0].load(Relaxed) + 56)
}

#[cfg(feature = "routes60")]
async fn h57(State(a): State<App>, Path(v): Path<u32>) -> StatusCode {
    a.0[1].store(v ^ 57, Relaxed);
    StatusCode::NO_CONTENT
}

#[cfg(feature = "routes60")]
fn h58(_: Req<'_, App>) -> Reply {
    Reply::html("<p>page 58</p>")
}

#[cfg(feature = "routes60")]
async fn h59(State(a): State<App>) -> StatusCode {
    let n = core::future::poll_fn(|_| core::task::Poll::Ready(a.0[3].load(Relaxed))).await;
    a.0[3].store(n + 59, Relaxed);
    StatusCode::ACCEPTED
}

#[cfg(not(feature = "routes10"))]
routes! {
    static ROUTES: App = {
    };
}

#[cfg(all(feature = "routes10", not(feature = "routes30")))]
routes! {
    static ROUTES: App = {
        GET "/page/0" => sync h0,
        GET "/api/v1" => h1,
        POST "/api/v2/{v}" => h2,
        PUT "/run/3" => h3,
        GET "/sum/4/{a}/{b}" => h4,
        GET "/page/5" => sync h5,
        GET "/api/v6" => h6,
        POST "/api/v7/{v}" => h7,
        GET "/page/8" => sync h8,
        PUT "/run/9" => h9,
    };
}

#[cfg(all(feature = "routes30", not(feature = "routes60")))]
routes! {
    static ROUTES: App = {
        GET "/page/0" => sync h0,
        GET "/api/v1" => h1,
        POST "/api/v2/{v}" => h2,
        PUT "/run/3" => h3,
        GET "/sum/4/{a}/{b}" => h4,
        GET "/page/5" => sync h5,
        GET "/api/v6" => h6,
        POST "/api/v7/{v}" => h7,
        GET "/page/8" => sync h8,
        PUT "/run/9" => h9,
        GET "/page/10" => sync h10,
        GET "/api/v11" => h11,
        POST "/api/v12/{v}" => h12,
        PUT "/run/13" => h13,
        GET "/sum/14/{a}/{b}" => h14,
        GET "/page/15" => sync h15,
        GET "/api/v16" => h16,
        POST "/api/v17/{v}" => h17,
        GET "/page/18" => sync h18,
        PUT "/run/19" => h19,
        GET "/page/20" => sync h20,
        GET "/api/v21" => h21,
        POST "/api/v22/{v}" => h22,
        PUT "/run/23" => h23,
        GET "/sum/24/{a}/{b}" => h24,
        GET "/page/25" => sync h25,
        GET "/api/v26" => h26,
        POST "/api/v27/{v}" => h27,
        GET "/page/28" => sync h28,
        PUT "/run/29" => h29,
    };
}

#[cfg(feature = "routes60")]
routes! {
    static ROUTES: App = {
        GET "/page/0" => sync h0,
        GET "/api/v1" => h1,
        POST "/api/v2/{v}" => h2,
        PUT "/run/3" => h3,
        GET "/sum/4/{a}/{b}" => h4,
        GET "/page/5" => sync h5,
        GET "/api/v6" => h6,
        POST "/api/v7/{v}" => h7,
        GET "/page/8" => sync h8,
        PUT "/run/9" => h9,
        GET "/page/10" => sync h10,
        GET "/api/v11" => h11,
        POST "/api/v12/{v}" => h12,
        PUT "/run/13" => h13,
        GET "/sum/14/{a}/{b}" => h14,
        GET "/page/15" => sync h15,
        GET "/api/v16" => h16,
        POST "/api/v17/{v}" => h17,
        GET "/page/18" => sync h18,
        PUT "/run/19" => h19,
        GET "/page/20" => sync h20,
        GET "/api/v21" => h21,
        POST "/api/v22/{v}" => h22,
        PUT "/run/23" => h23,
        GET "/sum/24/{a}/{b}" => h24,
        GET "/page/25" => sync h25,
        GET "/api/v26" => h26,
        POST "/api/v27/{v}" => h27,
        GET "/page/28" => sync h28,
        PUT "/run/29" => h29,
        GET "/page/30" => sync h30,
        GET "/api/v31" => h31,
        POST "/api/v32/{v}" => h32,
        PUT "/run/33" => h33,
        GET "/sum/34/{a}/{b}" => h34,
        GET "/page/35" => sync h35,
        GET "/api/v36" => h36,
        POST "/api/v37/{v}" => h37,
        GET "/page/38" => sync h38,
        PUT "/run/39" => h39,
        GET "/page/40" => sync h40,
        GET "/api/v41" => h41,
        POST "/api/v42/{v}" => h42,
        PUT "/run/43" => h43,
        GET "/sum/44/{a}/{b}" => h44,
        GET "/page/45" => sync h45,
        GET "/api/v46" => h46,
        POST "/api/v47/{v}" => h47,
        GET "/page/48" => sync h48,
        PUT "/run/49" => h49,
        GET "/page/50" => sync h50,
        GET "/api/v51" => h51,
        POST "/api/v52/{v}" => h52,
        PUT "/run/53" => h53,
        GET "/sum/54/{a}/{b}" => h54,
        GET "/page/55" => sync h55,
        GET "/api/v56" => h56,
        POST "/api/v57/{v}" => h57,
        GET "/page/58" => sync h58,
        PUT "/run/59" => h59,
    };
}
