# ESP32 Rust HTTP framework: performance and design research

Dec 28, 2026 · @Razin

Your best chance of beating the existing servers is in how responses reach TCP, how connections are managed, and how routes compile. A new protocol will not do it. No published ESP32 HTTP latency benchmark was found, and nothing here ran on a board, so treat every speed claim as a hypothesis to measure.

## What to build, in order

| Step | Build | Expected gain | Confidence |
| --- | --- | --- | --- |
| 1 | Single-commit response writer, keep-alive on, TX buffer of 4 × MSS or more, then Nagle off | Lower p99 | Inferred from source |
| 2 | Table or `match` router with handlers that return data | About 80% less flash growth per route than picoserve’s chain | Measured on size, with fewer features |
| 3 | 6 to 8 listeners, absolute deadlines, idle eviction | Survives browsers and Slowloris | Inferred from source |
| 4 | Raw-binary OTA with one erase per sector | About 4 times fewer sector erases than `esp-hal-ota` with 1 KB chunks | Erase behaviour read in source; writer tested on host |
| 5 | WebSocket with in-place word unmasking, gzip bundled assets | Fewer connections and requests | Unmasking tested on host |
| 6 | HTTPS through mbedtls-rs, with upstream patches for resumption | Security; faster reconnects once patched | Read in source |
| Later | HTTP/2 behind a feature flag on S3 with PSRAM; skip HTTP/3 | Small | Judgement |

## What changed in 2025 and 2026

- `esp-hal` reached 1.0 in October 2025 and is at 1.3.0.
- `esp-wifi` became `esp-radio`, now at 1.0.0-rc.0 with much better queue defaults.
- `picoserve` 0.21.0 removed the header-to-body flush.
- embassy-net `main` moved from smoltcp to xarxa; this is unreleased.
- `edge-http` 0.9.0 halved server memory.
- `esp-idf-svc` 0.54 fixes a WebSocket panic that let any client reset the chip. Upgrade if you compare against it.
- ESP-IDF 6.0 moved to Mbed TLS 4 and picolibc.

## Upstream fixes worth sending

- [ ] esp-idf-svc: check for `-1` in `EspHttpRawConnection::write`.
- [ ] mbedtls-rs: add session tickets or a session cache.
- [ ] mbedtls-rs: let servers choose key-exchange groups.

## Where the existing servers lose time

The biggest losses are in how responses reach TCP: extra segments, waits for ACKs, and too few sockets. Parsing speed matters much less. I found no published request-rate or latency benchmark for any of the three on ESP32, so the costs below come from reading source, not from measurement.

| Server | What the source does | Likely effect |
| --- | --- | --- |
| [picoserve](https://github.com/sammhicks/picoserve) 0.21.0 | Defaults to closing the connection after each request; idle keep-alive is 1 s | A new TCP handshake per API call unless you change it |
| picoserve | Formatted output (including JSON) that outgrows the TX buffer flushes, waits for ACK, then re-formats from the start | A large JSON body costs repeated serialization and stalls |
| picoserve | Flushes after every body; the example uses 1 KB socket buffers | Sub-MSS segments, so delayed ACK can stall each buffer |
| [edge-http](https://github.com/ivmarkov/edge-net) 0.9 | Writes status line and headers in many small pieces; chunked when no `Content-Length`; flushes on finish | Harmless-ish on embassy, many small `send()` calls on lwIP |
| edge-http | `edge-nal-embassy` offers no way to disable Nagle; the server runs 4 handlers by default | Tail held for ACK; browsers exhaust the handlers |
| [EspHttpServer](https://github.com/esp-rs/esp-idf-svc) | One task and one `select()` loop; handlers run inline with 5 s socket timeouts | One slow client blocks every other client |
| EspHttpServer | Status, each header and the body go out in separate `send()` calls | Small replies take 2+ segments and wait on the client’s ACK |
| EspHttpServer | The Rust wrapper drops your `Content-Length` and chunks bodies; defaults to 4 sockets with LRU purge | Extra framing bytes and connection churn with a 6-connection browser |

Three things to check before you build on these:

- **picoserve 0.21 already fixed one big stall.** Older releases flushed between headers and body; [issue #127](https://github.com/sammhicks/picoserve/issues/127) measured 50.5 ms from Windows against 14.9 ms from Ubuntu on a Pico W class board. Benchmark against 0.21, not 0.20.
- **[Issue #131](https://github.com/sammhicks/picoserve/issues/131) reports 0.21.0 stalling the embassy executor on ESP32.** Only its title was read, so its status is unknown.
- **esp-idf-svc has a real bug in the raw connection.** `EspHttpRawConnection::write` returns `Ok(len as _)` without checking for `-1`, so a socket error becomes a huge length and `write_all` panics. It is present in the published 0.54.2 release and on master at [commit c8bcc9d](https://github.com/esp-rs/esp-idf-svc/blob/master/src/http/server.rs). It would make a small upstream fix.

## Beating them on p99

Send each response in one commit, then turn Nagle off, then keep enough sockets listening. `TCP_NODELAY` on fragmented writes only produces tiny frames, so the order matters.

### Design rules

1. **One response, one commit.** Precompute the head at compile time and serialize JSON straight into the TX buffer, patching a fixed-width length field.
2. **Never call `flush()` on the keep-alive path.** In embassy-net it waits until the peer has ACKed everything. Flush only before close, with a timeout.
3. **Size TX to at least 4 × MSS** (about 5.8 KB).
4. **Separate accept capacity from buffer capacity.** smoltcp has no accept backlog, so run 6 to 8 listening sockets or use a listener with a queue.
5. **Treat p99 as loss and sleep.** A lost last segment waits for the retransmit timer (at least 1 s on smoltcp 0.13). Keep power save off and do not drop TX frames.
6. **Send fewer, smaller assets.** One bundle, precompressed gzip, hashed file names with `Cache-Control: immutable`, and ETags.

```rust
// Pattern sketch, not compiled. patch_len and MAX_JSON are yours to define.
const HEAD: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length:     \r\n\r\n";

sock.set_nagle_enabled(false);
let sent = sock.write_with(|tx| {
    if tx.len() < HEAD.len() + MAX_JSON {
        return (0, false); // caller takes the slow path
    }
    tx[..HEAD.len()].copy_from_slice(HEAD);
    let n = serde_json_core::to_slice(&value, &mut tx[HEAD.len()..]).unwrap();
    patch_len(&mut tx[..HEAD.len()], n); // trailing spaces are legal in a header value
    (HEAD.len() + n, true)
}).await?;
```

If the network runner sits on another core or an interrupt executor, it can transmit half a response between two writes. A single commit avoids that.

### The stack underneath is changing

[embassy-net on `main`](https://github.com/embassy-rs/embassy/blob/main/embassy-net/Cargo.toml) has replaced smoltcp with [xarxa](https://github.com/embassy-rs/xarxa) 0.15. The released embassy-net is still 0.9.1 on smoltcp. xarxa adds a `TcpListener` with an accept queue (backlog 4, buffers allocated on accept), Nagle and ACK-delay controls, and a 200 ms minimum retransmit timeout against 1000 ms in smoltcp 0.13. Its [own benchmark](https://github.com/embassy-rs/xarxa-bench) shows 86 Mbit/s TCP TX against 66 for smoltcp, but on an STM32F429 with wired Ethernet, not ESP32 Wi-Fi.

Design your transport trait so both stacks fit behind it. That is the cheapest way to get the accept queue when it ships.

### Wi-Fi settings

[esp-radio](https://github.com/esp-rs/esp-hal/blob/main/esp-radio/CHANGELOG.md) 1.0.0-rc.0 (December 2026) changed defaults that matter. Versions 0.18 and beta.1 used a TX queue of 3 and a burst size of 3, which caps the receive window and hurts uploads. rc.0 raises both queues to 32, removes the burst cap and retries refused TX frames. It still copies on RX and TX. Power save already defaults to off.

```rust
// esp-radio, needs the `unstable` feature. A starting point to measure, not a tuned result.
let cfg = ControllerConfig::default()
    .with_static_rx_buf_num(10)
    .with_dynamic_rx_buf_num(32)
    .with_dynamic_tx_buf_num(32)
    .with_rx_ba_win(16)
    .with_rx_queue_size(32)
    .with_tx_queue_size(32);
```

On ESP-IDF, power save defaults to `WIFI_PS_MIN_MODEM`, which can delay receive until the next DTIM beacon. Call `esp_wifi_set_ps(WIFI_PS_NONE)`. Then try these `sdkconfig` values (keys checked in source, values are my starting points):

```ini
CONFIG_LWIP_TCP_SND_BUF_DEFAULT=23040
CONFIG_LWIP_TCP_WND_DEFAULT=23040
CONFIG_LWIP_TCPIP_CORE_LOCKING=y
CONFIG_LWIP_IRAM_OPTIMIZATION=y
CONFIG_ESP_WIFI_IRAM_OPT=y
CONFIG_ESP_WIFI_RX_IRAM_OPT=y
CONFIG_LWIP_MAX_SOCKETS=16
CONFIG_ESP_WIFI_RX_BA_WIN=16
CONFIG_ESP_WIFI_TX_BA_WIN=16
```

RAM is the limit. Eight workers with 3 KB RX, 5.8 KB TX and 2 KB HTTP buffers come to about 87 KB before task futures, and that competes with Wi-Fi buffers.

## HTTP/2 and HTTP/3

Skip both for the first release. HTTP/2 is only worth a feature flag for HTTPS on an S3 with PSRAM, and HTTP/3 is not practical for a LAN device.

**HTTP/2**

- Browsers [do not speak cleartext HTTP/2](https://http2.github.io/faq/), so it needs TLS with ALPN.
- The [protocol](https://www.rfc-editor.org/rfc/rfc9113.html) sets floors: 16 KB minimum `MAX_FRAME_SIZE` and a fixed 65,535-byte initial connection window. A browser may send requests before it ACKs your settings, so budget the 4 KB HPACK decoder table anyway. Your encoder can be stateless.
- The gain is one TLS session instead of several. Espressif puts [one TLS socket at about 40 KB](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/protocols/esp_https_server.html) and first setup at about 2 s.
- A custom incremental parser would need about 11 to 13 KB per connection, excluding TLS and TCP. This is a design estimate, not a measurement.
- The only no\_std server crate found, [h2-net](https://github.com/jamesgober/h2-net) 0.3.2, needs `alloc`, is young, and will use well over 32 KB per connection. `micro-h2` is client only. `h2` needs std. On ESP-IDF, [nghttp2](https://components.espressif.com/components/espressif/nghttp) is the C option.

**HTTP/3**

- Chrome [refuses QUIC for certificates without a public root](https://groups.google.com/a/chromium.org/g/proto-quic/c/aoyy_Y2ecrI/m/R-Mdl9noBAAJ), including user-installed CAs (an older statement).
- Discovery through Alt-Svc needs a working HTTPS server first, so it adds code.
- `quinn-proto`, `quiche` and `noq-proto` are not no\_std. [quon](https://github.com/quic-rs/quic) is new and its handshake crate still needs std.

**What to do instead:** ship one or two bundled files with gzip, since Chrome and Firefox only offer Brotli over HTTPS. Mark hashed file names `immutable`. Multiplex live data over one WebSocket with your own channel byte, because each server-sent event stream takes one of the browser’s six connections.

## WebSocket masking and OTA streaming

Unmask in place inside the socket buffer, and upload firmware as a raw `PUT` instead of multipart. The three functions below passed 7 host tests on x86-64 (I re-ran them). They have not been cross-compiled or run on a board.

### Unmasking

picoserve 0.21, edge-ws 0.8 and embedded-websocket 0.9.5 all unmask one byte at a time, and picoserve needs the whole frame in its buffer. This version works a word at a time and resumes across split reads.

```rust
#[inline]
pub fn unmask(data: &mut [u8], key: [u8; 4], offset: usize) -> usize {
    let next = offset.wrapping_add(data.len());
    let p0 = offset & 3;
    // SAFETY: every bit pattern is a valid u32.
    let (head, words, tail) = unsafe { data.align_to_mut::<u32>() };
    for (i, b) in head.iter_mut().enumerate() { *b ^= key[(p0 + i) & 3]; }
    let p = (p0 + head.len()) & 3;
    let k = u32::from_ne_bytes(core::array::from_fn(|i| key[(p + i) & 3]));
    let mut quads = words.chunks_exact_mut(4);
    for q in &mut quads { q[0] ^= k; q[1] ^= k; q[2] ^= k; q[3] ^= k; }
    for w in quads.into_remainder() { *w ^= k; }
    for (i, b) in tail.iter_mut().enumerate() { *b ^= key[(p + i) & 3]; }
    next
}
```

Call it inside embassy-net’s `read_with`, which hands you the RX ring as `&mut [u8]`. Leave the S3’s SIMD unit alone: no save and restore of its registers was found in `esp-rtos`, so preemption could corrupt them. Wi-Fi is very likely the limit anyway.

### Firmware upload

A raw `PUT` gives you the exact size up front, needs no boundary scanning, and forces a CORS preflight that a multipart form does not. Send a SHA-256 header for integrity, and use signed images for authenticity.

The flash detail that matters: `Storage::write` in `esp-storage` (now deprecated) reads, erases and rewrites the whole 4 KB sector on every call. `esp-hal-ota` writes through it, so 1 KB chunks erase each sector about four times. This writer erases each sector once.

```rust
use embedded_storage::nor_flash::NorFlash;

#[repr(align(4))] struct Staging<const N: usize>([u8; N]);
pub struct OtaWriter<F: NorFlash, const N: usize> { flash: F, buf: Staging<N>, fill: usize, at: u32 }
#[derive(Debug)] pub enum OtaError<E> { TooBig, Flash(E) }

impl<F: NorFlash, const N: usize> OtaWriter<F, N> {
    const CHECK: () = assert!(N >= 16 && N % 16 == 0 && 4096 % N == 0);
    pub fn new(flash: F) -> Self {
        let () = Self::CHECK;
        Self { flash, buf: Staging([0xff; N]), fill: 0, at: 0 }
    }
    pub fn push(&mut self, mut d: &[u8]) -> Result<(), OtaError<F::Error>> {
        while !d.is_empty() {
            let n = d.len().min(N - self.fill);
            self.buf.0[self.fill..self.fill + n].copy_from_slice(&d[..n]);
            self.fill += n;
            d = &d[n..];
            if self.fill == N { self.flush()?; }
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), OtaError<F::Error>> {
        if self.fill == 0 { return Ok(()); }
        let len = (self.fill + 15) & !15;
        self.buf.0[self.fill..len].fill(0xff);
        if self.at as usize + len > self.flash.capacity() { return Err(OtaError::TooBig); }
        if self.at % 4096 == 0 {
            self.flash.erase(self.at, self.at + 4096).map_err(OtaError::Flash)?;
        }
        self.flash.write(self.at, &self.buf.0[..len]).map_err(OtaError::Flash)?;
        self.at += self.fill as u32;
        self.fill = 0;
        Ok(())
    }
    pub fn finish(mut self) -> Result<u32, OtaError<F::Error>> { self.flush()?; Ok(self.at) }
}
```

With a 1 KB HTTP read, 1 KB staging, the 3 KB partition table and a 256-byte bounce buffer, OTA needs about 5.3 KB plus TCP buffers.

### Multipart, if you must

Boundaries cannot contain a carriage return, so the scanner needs no carry buffer and keeps only a 74-byte pattern. It handles one file part.

```rust
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> { BadBoundary, BadHead, Sink(E) }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Head { seen: usize, crlf: u8 }, Body { matched: usize }, Done }
pub struct FileUpload { pat: [u8; 74], len: usize, phase: Phase }

impl FileUpload {
    pub fn new(boundary: &[u8]) -> Option<Self> {
        if boundary.is_empty() || boundary.len() > 70 || boundary.contains(&b'\r') { return None; }
        let mut pat = [0; 74];
        pat[..4].copy_from_slice(b"\r\n--");
        pat[4..4 + boundary.len()].copy_from_slice(boundary);
        Some(Self { pat, len: 4 + boundary.len(), phase: Phase::Head { seen: 0, crlf: 0 } })
    }
    /// false at end of body means a truncated upload.
    pub fn is_done(&self) -> bool { self.phase == Phase::Done }

    pub fn feed<E>(&mut self, mut chunk: &[u8],
        mut sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), Error<E>> {
        if let Phase::Head { mut seen, mut crlf } = self.phase {
            let dash = self.len - 2; // "--boundary"
            let (mut used, mut end) = (0, false);
            for &b in chunk {
                used += 1;
                if seen < dash && b != self.pat[2 + seen] { return Err(Error::BadBoundary); }
                if (seen == dash && b != b'\r') || (seen == dash + 1 && b != b'\n') {
                    return Err(Error::BadHead);
                }
                seen += 1;
                if seen > 512 { return Err(Error::BadHead); }
                crlf = if b == b"\r\n\r\n"[crlf as usize] { crlf + 1 } else { u8::from(b == b'\r') };
                if crlf == 4 { end = true; break; }
            }
            chunk = &chunk[used..];
            self.phase = if end { Phase::Body { matched: 0 } } else { Phase::Head { seen, crlf } };
        }
        let Phase::Body { matched } = self.phase else { return Ok(()) };
        let n = self.len;
        let (mut m, mut carried, mut i) = (matched, matched, 0);
        while i < chunk.len() {
            if m == 0 {
                match chunk[i..].iter().position(|&b| b == b'\r') {
                    Some(p) => { i += p + 1; m = 1; }
                    None => break,
                }
            } else if chunk[i] == self.pat[m] {
                m += 1; i += 1;
                if m == n {
                    let end = i - (n - carried);
                    if end > 0 { sink(&chunk[..end]).map_err(Error::Sink)?; }
                    self.phase = Phase::Done;
                    return Ok(());
                }
            } else {
                // false alarm; bytes held from earlier chunks equal pat[..carried]
                if carried > 0 { sink(&self.pat[..carried]).map_err(Error::Sink)?; carried = 0; }
                m = 0; // re-examine chunk[i]
            }
        }
        let safe = chunk.len() - (m - carried);
        if safe > 0 { sink(&chunk[..safe]).map_err(Error::Sink)?; }
        self.phase = Phase::Body { matched: m };
        Ok(())
    }
}
```

### Flash stalls

- During each flash operation `esp-hal` turns caches off and masks interrupts on the current core. On ESP32 and S3 it also parks the other core, so never write while holding a lock that core needs. C3 and C6 are single core, so everything waits.
- On `esp-idf-svc`, `initiate_update()` erases the whole partition first. Use `initiate_update_with_known_size(len)`.

## Routing without monomorphization bloat

Have handlers return data to one non-generic writer, and dispatch through a `.rodata` table of function pointers. With 30 routes on RISC-V this measured 13.9 KB against 81.6 KB for picoserve’s router, though the small router does much less.

[picoserve’s router](https://github.com/sammhicks/picoserve/blob/main/picoserve/src/routing.rs) grows because every `.route()` returns a new nested type, each with seven method slots and its own response-writing code. At 60 routes it stopped compiling until the recursion limit was raised.

### Measured sizes

`.text` plus `.rodata` in bytes, `opt-level="s"`, fat LTO, 1 codegen unit, `panic="abort"`. RISC-V is `riscv32imc` on rustc 1.100.1; Xtensa is `esp32s3` on the esp 1.100.0.0 toolchain.

| Router | RISC-V 10 routes | RISC-V 30 | RISC-V 60 | Xtensa 30 | Connection future, 10/30/60 routes |
| --- | --- | --- | --- | --- | --- |
| picoserve chain | 50,083 | 81,641 | 129,181 | 97,330 | 2488 / 2648 / 2888 |
| picoserve + one `match` service | 23,869 | 27,789 | 34,805 | 32,654 | 2288 flat |
| Nested `async fn` chain | 9,699 | 21,069 | 37,101 | 24,002 | 652 / 1692 / 3252 |
| Fn-pointer table, all async | 7,389 | 11,783 | 18,415 | 12,030 | 208 flat |
| Static `match` | 6,487 | 9,611 | 14,167 | 10,262 | 100 flat |
| Hybrid table (below) | 8,505 | 13,883 | 22,013 | 13,964 | 440 flat |

Read these with care. The picoserve rows include its HTTP parser and extractors, so compare slopes more than totals. The `match` service version loses 405, HEAD and percent-decoding. Handlers were tiny and synthetic. No cycles, latency or stack depth were measured.

**Practical choices**

- Keeping picoserve? Replace only its router with `from_service(match)` and save most of the growth.
- Can list every route in one place? A `macro_rules!` that emits a `match` is smallest and needs no `unsafe`.
- Want composable registration? Use the table below.

### Table router

It builds for riscv32imc, riscv32imac and esp32s3, and its host test passes. It has not been run under Miri or on a board.

**One soundness fix matters.** The research draft exposed `dispatch` and `Slot` publicly. I showed that safe code could `mem::forget` a pending request and reuse the slot, overwriting a pinned future without dropping it. That can be undefined behaviour with timers or wakers. Both are now `pub(crate)`: keep `Slot` as a local inside your connection task, and never forget that future.

```rust
use core::{future::Future, marker::PhantomData, mem::{self, MaybeUninit}, pin::Pin, ptr::NonNull};
use core::{str::FromStr, task::{Context, Poll}};

#[derive(Clone, Copy, PartialEq)] pub enum Method { Get, Post, Put, Delete }
pub struct Req<'a> { pub method: Method, pub path: &'a str, pub param: &'a str,
    pub body: &'a [u8], pub out: &'a mut [u8] /* per-connection scratch */ }
#[derive(Debug, PartialEq)] pub enum Body { Static(&'static [u8]), Out(usize), Empty }
#[derive(Debug, PartialEq)] pub struct Reply { pub status: u16, pub ctype: &'static str, pub body: Body }
impl Reply { pub const fn status(status: u16) -> Self { Self { status, ctype: "", body: Body::Empty } } }
pub trait IntoReply { fn into_reply(self) -> Reply; }
impl IntoReply for Reply { fn into_reply(self) -> Reply { self } }
impl IntoReply for &'static str {
    fn into_reply(self) -> Reply { Reply { status: 200, ctype: "text/plain", body: Body::Static(self.as_bytes()) } }
}
// Extractors yield owned values, so `Req` is not held across `.await`.
pub trait FromReq: Sized { fn from_req(r: &Req<'_>) -> Result<Self, Reply>; }
pub struct Param<T>(pub T);
impl<T: FromStr> FromReq for Param<T> {
    fn from_req(r: &Req<'_>) -> Result<Self, Reply> { r.param.parse().map(Param).map_err(|_| Reply::status(400)) }
}

// `M` only disambiguates the impls.
pub trait Handler<M>: Copy + 'static { fn call<'a>(self, req: Req<'a>) -> impl Future<Output = Reply> + 'a; }
pub struct NoArgs; pub struct OneArg<A>(PhantomData<A>); pub struct ByReq;
impl<F, R: IntoReply> Handler<NoArgs> for F where F: AsyncFn() -> R + Copy + 'static {
    fn call<'a>(self, _: Req<'a>) -> impl Future<Output = Reply> + 'a { async move { self().await.into_reply() } }
}
impl<F, A: FromReq + 'static, R: IntoReply> Handler<OneArg<A>> for F where F: AsyncFn(A) -> R + Copy + 'static {
    fn call<'a>(self, req: Req<'a>) -> impl Future<Output = Reply> + 'a {
        let arg = A::from_req(&req);
        async move { match arg { Ok(a) => self(a).await.into_reply(), Err(e) => e } }
    }
}
impl<F, R: IntoReply> Handler<ByReq> for F where F: for<'b> AsyncFn(Req<'b>) -> R + Copy + 'static {
    fn call<'a>(self, req: Req<'a>) -> impl Future<Output = Reply> + 'a { async move { self(req).await.into_reply() } }
}

// dyn Future in a fixed buffer: no heap, oversize is a build error.
pub(crate) const SLOT: usize = 256;
#[repr(C, align(8))] pub(crate) struct Slot([MaybeUninit<u8>; SLOT]);
struct SlotFuture<'a>(NonNull<dyn Future<Output = Reply> + 'a>, PhantomData<&'a mut Slot>);
impl Slot {
    pub(crate) const fn new() -> Self { Self([MaybeUninit::uninit(); SLOT]) }
    fn place<'a, F: Future<Output = Reply> + 'a>(&'a mut self, f: F) -> SlotFuture<'a> {
        const { assert!(size_of::<F>() <= SLOT, "handler future larger than SLOT") };
        const { assert!(align_of::<F>() <= 8, "handler future over-aligned") };
        let p = self.0.as_mut_ptr().cast::<F>();
        // SAFETY: size and alignment checked; slot exclusively borrowed for 'a.
        unsafe {
            p.write(f);
            let d: *mut (dyn Future<Output = Reply> + 'a) = p;
            SlotFuture(NonNull::new_unchecked(d), PhantomData)
        }
    }
}
impl Future for SlotFuture<'_> {
    type Output = Reply;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Reply> {
        // SAFETY: the future never moves while this handle exists, and
        // only crate code, which never forgets it, can create one.
        unsafe { Pin::new_unchecked(self.0.as_mut()).poll(cx) }
    }
}
impl Drop for SlotFuture<'_> { fn drop(&mut self) { unsafe { core::ptr::drop_in_place(self.0.as_ptr()) } } }

// Route table: plain data in .rodata.
type SyncFn = for<'a> fn(Req<'a>) -> Reply;
type AsyncErased = for<'a> fn(Req<'a>, &'a mut Slot) -> SlotFuture<'a>;
#[derive(Clone, Copy)] enum Run { Sync(SyncFn), Async(AsyncErased) }
pub struct Route { method: Method, path: &'static str, run: Run }

fn erased<'a, H: Handler<M>, M>(req: Req<'a>, slot: &'a mut Slot) -> SlotFuture<'a> {
    const { assert!(size_of::<H>() == 0, "handlers must be capture-free") };
    // SAFETY: H is zero-sized and Copy, and `route` was given a value of it.
    let h: H = unsafe { mem::zeroed() };
    slot.place(h.call(req))
}
pub const fn route<H: Handler<M>, M>(method: Method, path: &'static str, _h: H) -> Route {
    Route { method, path, run: Run::Async(erased::<H, M>) }
}
pub const fn route_sync(method: Method, path: &'static str, f: SyncFn) -> Route {
    Route { method, path, run: Run::Sync(f) }
}
/// "/a/b" is exact; "/a/{}" captures the last segment.
fn matches<'p>(pat: &str, path: &'p str) -> Option<&'p str> {
    match pat.strip_suffix("{}") {
        None => (pat == path).then_some(""),
        Some(pre) => path.strip_prefix(pre).filter(|s| !s.is_empty() && !s.contains('/')),
    }
}
/// Not generic: one copy however many routes exist.
pub(crate) async fn dispatch(routes: &'static [Route], mut req: Req<'_>, slot: &mut Slot) -> Reply {
    let mut miss = 404;
    for r in routes {
        let Some(param) = matches(r.path, req.path) else { continue };
        if r.method != req.method { miss = 405; continue }
        req.param = param;
        return match r.run { Run::Sync(f) => f(req), Run::Async(f) => f(req, slot).await };
    }
    Reply::status(miss)
}
```

Registering routes looks like this:

```rust
fn index(_: Req<'_>) -> Reply { "ok".into_reply() }
async fn led(Param(n): Param<u8>) -> Reply { Reply::status(if n < 8 { 204 } else { 404 }) }

pub static ROUTES: &[Route] = &[
    route_sync(Method::Get, "/", index),
    route(Method::Post, "/led/{}", led),
];
```

The `Reply` value is also what lets one writer commit head and body together, as described above. OTA and WebSocket handlers need a third `Run` kind that borrows the connection.

### Alternatives

- `async fn` in `dyn Trait` is not stable; it is a [2026 project goal](https://goals.rust-lang.org/2026/afidt-box.html). `dynosaur` boxes, so it needs `alloc`. [dynify](https://github.com/loichyan/dynify) takes caller buffers but was not measured.
- Skip `phf` at this scale: at 30 keys its lookup measured 2,918 bytes against 1,158 for a linear table, built with immediate-abort.
- [matchit](https://github.com/ibraheemdev/matchit) 0.9.2 needs std.

## Hardware crypto and TLS

Use [mbedtls-rs](https://github.com/esp-rs/mbedtls-rs) 0.4.0 for HTTPS, behind an `embedded-io-async` boundary so the same framework serves plain HTTP. It needs `alloc`, and it will not match ESP-IDF handshake speed on every chip.

| Stack | Server support | Note |
| --- | --- | --- |
| mbedtls-rs 0.4.0 | Yes | no\_std + alloc, TLS 1.2 and 1.3, ALPN; formerly `esp-mbedtls` |
| [embedded-tls](https://github.com/embassy-rs/embedded-tls) 0.19 | No | Client only; a [server PR](https://github.com/embassy-rs/embedded-tls/pull/188) is not in main |
| [rustls](https://github.com/rustls/rustls) 0.23 | Yes | no\_std + alloc, no ESP hardware provider found; C3 likely needs a fork (no atomic pointers) |

### What each chip accelerates

|  | ESP32 | S3 | C3 | C6 |
| --- | --- | --- | --- | --- |
| AES key sizes | 128/192/256 | 128/256 | 128/256 | 128/256 |
| SHA-1/256 in mbedtls hooks | No (silicon exists) | Yes | Yes | Yes |
| RSA modexp, max bits | 4096 | 4096 | 3072 | 3072 |
| ECC P-256 | No | No | No | Yes |
| X25519 | No | No | No | No |
| HMAC peripheral | No | Yes | Yes | Yes |

The `esp-hal` 1.3 crypto drivers (AES, SHA, RSA, ECC, HMAC) all need the `unstable` feature, and there is no Digital Signature driver.

### The handshake trap on C6

Chrome sends X25519MLKEM768 and X25519 key shares. The bundled Mbed TLS server takes the first client share that matches an enabled group, so it will likely pick X25519 in software and leave the C6 ECC unit idle. This is inferred from both sources; confirm with a packet capture.

The published crate lets only clients choose groups. I checked: `ServerSessionConfig` has no `key_exchange_groups`, though the plumbing exists for the client. You can drop the `curve-curve25519` feature to force P-256, at the cost of one extra round trip (HelloRetryRequest) and a from-source C build. Measure both.

### No session resumption yet

mbedtls-rs configures no session cache or ticket callback, so every new connection is a full handshake. The C code is already compiled in, so exposing it is a high-value upstream PR, as is a server-side group selector.

### Server setup

```rust
// adapted from repo examples, not compiled
let mut accel = EspAccel::new()
    .with_sha(p.SHA).with_rsa(p.RSA).with_aes(p.AES) // ESP32: no with_sha
    .with_ecc(p.ECC);                                // C6 only of these four
let queue = accel.start();
let _hooks = unsafe { queue.hook() };               // keep both alive
let _entropy = TrngSource::new(p.RNG, p.ADC1);      // ESP32 also takes I2S0
let tls = Tls::new(mk_static!(Trng, Trng::try_new().unwrap()))?;

let conf = SessionConfig::Server(ServerSessionConfig::new(Credentials {
    certificate: Certificate::new_no_copy(CERT_DER)?,
    private_key: PrivateKey::new(X509::DER(KEY_DER), None)?,
}.into()));
let mut session = Session::new(tls.reference(), socket, &conf)?;
```

### RAM and performance

- Default record buffers are 16 KB in and 16 KB out per connection. Browsers will not negotiate smaller records, so keep input at 16 KB; output can drop to 4 KB if your certificate fits.
- Plan for 1 to 2 TLS sessions on C3. Keep connections alive and use a WebSocket for frequent data.
- The AES hook processes one block per queue operation, and GHASH stays in software. Benchmark with and without `.with_aes()`, and against ChaCha20-Poly1305.
- Handshake maths is synchronous CPU work and can stall the executor. Isolate it in its own task.
- No bare-metal Rust server handshake timings were found. One [ESP-IDF client on S3](https://github.com/esphome/esphome/pull/19958) went from about 2.1 s to 1.7 s with hardware bignum, which is not a server figure.

### Certificates on a LAN

Use plain HTTP on a trusted LAN, or a private CA with one ECDSA P-256 certificate per device for fleets you control. A public certificate for a name that resolves to a private address also works, but needs automated renewal. Keep self-signed certificates for development.

## Rate limiting, CSRF and token auth without a heap

All of this fits in fixed arrays. The snippets below passed 5 host tests (re-run by me); they are not cross-compiled. Crates: `hmac` 0.13, `sha2` 0.11, `subtle` 2.6, `base64ct` 1.8, `serde-json-core` 0.7.

### Rate limiter (GCRA)

One `u64` of state per client. It fails closed when the table is full, so an attacker rotating addresses cannot reset other clients’ limits, though new clients can be locked out. Run it at TCP accept, before any TLS handshake.

```rust
#[derive(Clone, Copy)]
struct Slot { key: u32, tat_ms: u64 }
pub struct Gcra<const N: usize> { slots: [Slot; N], emission_ms: u64, tolerance_ms: u64 }

impl<const N: usize> Gcra<N> {
    pub const fn new(emission_ms: u64, burst: u32) -> Self {
        assert!(N > 0 && burst > 0 && emission_ms > 0);
        Self {
            slots: [Slot { key: 0, tat_ms: 0 }; N],
            emission_ms,
            tolerance_ms: (burst as u64 - 1) * emission_ms,
        }
    }
    /// Ok(()) to admit, Err(retry_after_ms) to answer 429.
    pub fn check(&mut self, key: u32, now_ms: u64) -> Result<(), u64> {
        let (mut pick, mut idle) = (None, None);
        for (i, s) in self.slots.iter().enumerate() {
            if s.key == key { pick = Some(i); break; }
            if s.tat_ms <= now_ms { idle = Some(i); }
        }
        let Some(i) = pick.or(idle) else { return Err(self.emission_ms) };
        let s = &mut self.slots[i];
        let tat = if s.key == key { s.tat_ms.max(now_ms) } else { now_ms };
        let ahead = tat - now_ms;
        if ahead > self.tolerance_ms { return Err(ahead - self.tolerance_ms); }
        *s = Slot { key, tat_ms: tat + self.emission_ms };
        Ok(())
    }
}
```

### Session token instead of JWT

When the device issues its own tokens, use a 43-character opaque token: expiry, session ID and a truncated HMAC. With a fresh TRNG key at each boot and uptime as the clock, you need no RTC, and a reboot revokes everything.

```rust
fn mac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("any length ok");
    for p in parts { m.update(p); }
    m.finalize().into_bytes().into()
}

pub fn verify(key: &[u8; 32], token: &[u8], now_s: u64) -> Option<[u8; 8]> {
    if token.len() != 43 { return None; }
    let mut raw = [0u8; 32]; // exp(8) | sid(8) | tag(16)
    if Base64UrlUnpadded::decode(token, &mut raw).ok()?.len() != 32 { return None; }
    let tag = mac(key, &[b"sess-v1", &raw[..16]]);
    if !bool::from(tag[..16].ct_eq(&raw[16..])) { return None; }
    if now_s >= u64::from_be_bytes(raw[..8].try_into().ok()?) { return None; }
    raw[8..16].try_into().ok()
}
```

If an external issuer forces HS256 JWT: verify the signature before parsing any JSON, require `alg` to be `HS256`, reject `crit`, check `aud` and `exp`, and decode into a caller-provided scratch buffer. External `exp` needs real time, so fail closed until the first time sync.

### CSRF and DNS rebinding

- Accept `Sec-Fetch-Site` of `same-origin` or `none`, otherwise compare the full `Origin`. Browsers [omit `Sec-Fetch-*` on plain HTTP](https://w3c.github.io/webappsec-fetch-metadata/), so the fallback is mandatory.
- With cookie auth, also require a header token `HMAC(key, "csrf-v1" || sid)`, compared in constant time. Bearer-token APIs need no CSRF token.
- Check `Host` against an exact allow-list (mDNS name, current IP, port) on every request, including WebSocket upgrades. Answer 421 otherwise.

## Resilience against network abuse

Stack timeouts alone will not stop a hostile client; you need your own absolute deadlines. On released smoltcp, `set_timeout` only measures inbound silence, so a one-byte trickle or a zero-window ACK resets it ([source](https://github.com/smoltcp-rs/smoltcp/blob/main/src/socket/tcp.rs)). Keep-alive removes dead peers, never live attackers.

| Threat | Weak spot | Defence |
| --- | --- | --- |
| Slow headers | esp\_http\_server parses on its only task; edge-http has no head deadline | Absolute head deadline, then `abort()` |
| Slow body or slow read | picoserve’s 1 s write timeout is per operation | Deadline that grows with bytes moved (minimum rate) |
| Half-open handshake | picoserve’s `listen_and_serve` sets no timeout before `accept` | Set a short timeout before `accept` |
| Connection flood | smoltcp has no backlog; busy pool means RST | Spare listener, evict oldest idle, per-IP cap |
| Wi-Fi blip | With DHCP, link loss drops the address and resets sockets | One link watcher, abort workers, back off reconnects |

### Accept and deadlines

```rust
// embassy-net 0.9.1 pattern, not compiled
let mut s = TcpSocket::new(stack, rx, tx);
s.set_timeout(Some(Duration::from_secs(3)));      // bounds SYN-RECEIVED
if s.accept(80).await.is_err() || s.state() == State::Closed { continue; }
s.set_keep_alive(Some(Duration::from_secs(10)));  // dead peers
s.set_timeout(Some(Duration::from_secs(30)));

/// Deadline for a transfer that has moved `bytes` so far.
fn due(start: Instant, bytes: usize) -> Instant {
    const MIN_BPS: u64 = 2048;
    start + Duration::from_secs(2) + Duration::from_millis(bytes as u64 * 1000 / MIN_BPS)
}

async fn send_all(s: &mut TcpSocket<'_>, mut d: &[u8], start: Instant, sent: &mut usize)
    -> Result<(), Fail> {
    while !d.is_empty() {
        let n = with_deadline(due(start, *sent), s.write(d)).await
            .map_err(|_| Fail::Slow)?
            .map_err(|_| Fail::Io)?;
        d = &d[n..];
        *sent += n;
    }
    Ok(())
}
```

Use the same `due()` for body reads and the final flush. SSE and WebSocket need ping/pong deadlines instead. picoserve users can apply the accept settings by calling `Server::serve` with their own socket.

### Eviction and reconnect

Keep one socket listening at all times: when none is free, signal the longest-idle keep-alive connection to close. Cap connections per IP by evicting that IP’s oldest idle socket, since browsers open about six.

Avoid a subtle trap: `wait_link_up`, `wait_config_down` and similar share one waker registration. Several tasks awaiting them keep waking each other. Run one watcher task and fan the state out through a `Watch`.

```rust
// esp-radio reconnect with attempt timeout and backoff, not compiled
let mut ms = 250;
loop {
    match with_timeout(Duration::from_secs(15), ctl.connect_async()).await {
        Ok(Ok(_)) => { ms = 250; let _ = ctl.wait_for_disconnect_async().await; }
        Ok(Err(e)) => log_reason(e),
        Err(_) => { let _ = with_timeout(Duration::from_secs(2), ctl.disconnect_async()).await; }
    }
    Timer::after_millis(ms + jitter(ms / 4)).await;
    ms = (ms * 2).min(30_000);
}
```

Feed the hardware watchdog from a health task that checks worker heartbeats and listener availability. Do not require Wi-Fi to be up, or an access point outage becomes a reboot loop.

### ESP-IDF side

| Setting | esp-idf-svc 0.54 | Note |
| --- | --- | --- |
| `max_open_sockets` | 4 (IDF default 7) | Must be at most `LWIP_MAX_SOCKETS` minus 3 |
| `lru_purge_enable` | true | Can evict real clients |
| `recv_wait_timeout`, `send_wait_timeout` | Hard-coded 5 s | Changing needs FFI or a patch |
| `keep_alive` | Off | Set idle, interval and probe count |
| `so_linger` | Off | Zero linger sends RST and can truncate unsent data |

To stop slow handlers blocking the single server task, use `httpd_req_async_handler_begin` or write your own server over `std::net`.

## Build flags and Xtensa vs RISC-V

Build your own code with `opt-level = "s"` or `"z"`, but keep `esp-hal` and `esp-radio` at 3. [esp-hal](https://github.com/esp-rs/esp-hal) warns that `s` or `z` on itself can fail to link, or lock up Xtensa chips.

```toml
# Cargo.toml
[profile.release]
opt-level = "s"
lto = "fat"
codegen-units = 1
panic = "abort"
debug = 2                # stays in the ELF, not in flash
[profile.release.package.esp-hal]
opt-level = 3
[profile.release.package.esp-radio]
opt-level = 3
```

```toml
# .cargo/config.toml (modelled on esp-generate; not built against esp-hal)
[target.riscv32imc-unknown-none-elf]      # C3
rustflags = ["-C", "target-feature=+relax"]   # drop on Rust 1.102 or later
[target.riscv32imac-unknown-none-elf]     # C6
rustflags = ["-C", "target-feature=+relax"]
[target.xtensa-esp32s3-none-elf]          # ESP32: xtensa-esp32-none-elf
rustflags = ["-C", "link-arg=-nostartfiles"]
[unstable]
build-std = ["core", "alloc"]
```

### Effect on size, 30 routes on RISC-V, bytes

| Setting (fat LTO) | picoserve router | Table router |
| --- | --- | --- |
| `s` | 81,641 | 11,783 |
| `z` | 71,256 | 12,572 |
| `2` | 94,330 | 12,041 |
| `3` | 98,356 | 13,117 |
| `s`, no panic location or fmt-debug | 71,631 | 10,389 |
| `s`, immediate-abort | 68,431 | 7,316 |
| `z`, immediate-abort | 56,703 | 6,644 |

- `z` is not always smaller than `s`. Measure your own build.
- Your app crate’s level governs generic library code. With the base at `z`, building the app crate at 3 took picoserve from 71 KB to 102 KB.
- Linker relaxation is off by default for `riscv32imc` up to Rust 1.101. Turning it on saved 4.5 KB in the picoserve build; it is untested with esp-hal linker scripts.
- Immediate-abort changed syntax and needs nightly: use `panic = "immediate-abort"` with `cargo-features = ["panic-immediate-abort"]`. You lose panic messages. The old `build-std-features` flag is now a compile error.

### Target differences

|  | ESP32 and S3 (Xtensa) | C3 and C6 (RISC-V) |
| --- | --- | --- |
| Toolchain | esp fork through `espup` | Upstream Rust |
| Cores | Two: put HTTP and the network runner away from the Wi-Fi core and measure | One: keep work between yields short, or ACKs are delayed |
| Flash writes | Other core is parked | Everything waits |
| TLS acceleration | RSA, AES, SHA; no ECC | C6 adds P-256; C3 has no ECC |
| `lwIP` core locking | Not set in ESP-IDF’s iperf defaults | Set in them |

### Latency and memory placement

Code that runs from flash can stall on cache misses. Use 80 MHz QIO flash, and reserve `#[esp_hal::ram]` for interrupt handlers and hot byte loops such as unmasking. This is Espressif’s guidance plus my inference; nothing here was timed.

## Benchmark plan and open questions

Compare open-loop at identical request rates, because closed-loop tools hide the stalls that make up p99. Find each server’s maximum first, then test all of them at 50, 70 and 90% of the weakest one.

```bash
wrk2 -t1 -c4 -d120s -R$RATE --latency http://$IP/api
oha -z 120s -c 4 -q $RATE --latency-correction http://$IP/api
```

**Keep it fair**

- Same board, clock, flash mode, access point, channel and antenna position. Log RSSI.
- Power save off for every build.
- Equal total RAM, equal connection count, byte-identical responses, keep-alive on.
- Wired load generator. At least 5 interleaved runs each; report median and range.
- Test from both Windows and Linux clients, since their delayed-ACK timing differs.

**Scenarios:** tiny GET, 1 KB JSON, POST, a dashboard of 8 to 10 assets over 6 connections, a new connection per request, and an OTA upload. Capture packets and count segments per response, resets and retransmits. p99.9 needs far longer runs: 100 requests/s for 60 s leaves only about 6 samples above it.

**Abuse suite** (your own board on an isolated network)

```bash
slowhttptest -H -c 32 -r 16 -i 3 -l 120 -p 3 -u http://$IP/            # slow headers
slowhttptest -B -c 32 -r 16 -i 3 -s 8192 -t POST -l 120 -u http://$IP/api
slowhttptest -X -c 32 -r 16 -w 1 -y 2 -n 5 -z 1 -l 120 -u http://$IP/big.js
```

Also open idle connections that send nothing, drop a client’s packets to leave a half-open socket, and reboot the access point. Pass when a 1 request/s canary keeps its success rate during each attack and every listener recovers afterwards.

**Open questions**

- [ ] What is picoserve issue #131, and does it affect your chip?
- [ ] Does a single-commit writer beat picoserve 0.21 on segments per response?
- [ ] Does xarxa’s accept queue remove resets under a browser load?
- [ ] How does `esp_https_server` behave while a handshake is in progress?

## Source revisions read

Code claims refer to these revisions, so recheck them if you build later than December 2026.

| Project | Revision |
| --- | --- |
| [picoserve](https://github.com/sammhicks/picoserve) | 0.21.0, commit a571a40 |
| [edge-net](https://github.com/ivmarkov/edge-net) | edge-http 0.9.0, commit 1da8bf2 |
| [esp-idf-svc](https://github.com/esp-rs/esp-idf-svc) | 0.54.2 and commit c8bcc9d |
| [esp-hal and esp-radio](https://github.com/esp-rs/esp-hal) | commit 4ea7589 |
| [embassy](https://github.com/embassy-rs/embassy) | commit f25d340 |
| [smoltcp](https://github.com/smoltcp-rs/smoltcp) | commit 9061cfc |
| [ESP-IDF](https://github.com/espressif/esp-idf) | commit 8b02bb0 |
| [mbedtls-rs](https://github.com/esp-rs/mbedtls-rs) | 0.4.0 and commit 81f3f64 |
