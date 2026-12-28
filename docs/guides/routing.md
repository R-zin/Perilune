# Routing

A route table is plain data in flash. You list every route in one `routes!` block, and each
handler is an ordinary function that returns a value.

## Complete example

```rust
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use perilune::{Path, Query, Reply, Req, State, StatusCode, Text, host, routes};

// State shared by all requests. It is a `static`, so change it through atomics or a mutex.
struct App {
    hits: AtomicU32,
}
static APP: App = App { hits: AtomicU32::new(0) };

#[derive(serde::Deserialize)]
struct Paging {
    page: Option<u32>,
}

// `sync` handlers are plain functions. They need no future slot.
fn index(req: Req<'_, App>) -> Reply {
    req.state().hits.store(req.state().hits.load(Relaxed) + 1, Relaxed);
    Reply::html("<h1>Moon base</h1>")
}

async fn hits(State(app): State<App>) -> Text<u32> {
    Text(app.hits.load(Relaxed))
}

// One `Path` argument per capture, in the order of the pattern.
async fn relay(Path(board): Path<u8>, Path(relay): Path<u8>) -> Result<Text<u8>, StatusCode> {
    if relay < 8 { Ok(Text(board * 8 + relay)) } else { Err(StatusCode::NOT_FOUND) }
}

async fn log(Query(q): Query<Paging>) -> Text<u32> {
    Text(q.page.unwrap_or(1))
}

routes! {
    static ROUTES: App = {
        GET "/" => sync index,
        GET "/hits" => hits,
        GET "/boards/{board}/relays/{relay}" => relay,
        GET "/log" => log,
    };
}

// The same table runs on your computer, without a board.
fn get(path: &str) -> String {
    let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\n\r\n");
    String::from_utf8(host::serve(ROUTES, &APP, request.as_bytes()).output).unwrap()
}

assert!(get("/").ends_with("<h1>Moon base</h1>"));
assert!(get("/hits").ends_with("\r\n\r\n1"));
assert!(get("/boards/2/relays/3").ends_with("\r\n\r\n19"));
assert!(get("/boards/2/relays/9").starts_with("HTTP/1.1 404 "));
assert!(get("/boards/moon/relays/3").starts_with("HTTP/1.1 400 "));
assert!(get("/log?page=4").ends_with("\r\n\r\n4"));
```

## Expected output

`GET /hits` answers with one TCP segment that holds all of this:

```text
HTTP/1.1 200 OK
Content-Type: text/plain; charset=utf-8
Content-Length: 1

1
```

## Rules

- **The first matching route wins.** A route that an earlier one hides is a compile error.
- **A capture is a whole path segment**, never empty. A pattern has at most four.
- **Fixed segments are compared as sent.** `/%68its` is not `/hits`. Captures are decoded.
- **`/hits` and `/hits/` are different.**
- **`HEAD` uses the `GET` route.** A path that exists with other methods gives 405 and an `Allow` header.
- A handler takes up to six extractors: `State`, `Path`, `Query`, `Json`, or your own `FromReq`. Or it
  takes the whole `Req` and returns a `Reply`.

## Cost

| | Bytes |
| --- | --- |
| Flash per route, handler included | about 290 on RISC-V and 210 on Xtensa |
| RAM per route | 0 |
| RAM per connection for the running handler | 256, the slot |

The flash figures come from `python3 benches/size/run.py`, for small handlers in a fixed mix. Yours
will differ.

## Common mistakes

- **`handler future is larger than the router slot`.** The handler keeps too much across an `.await`.
  Shorten its buffers, or give the table bigger slots with `static ROUTES: App [512] = { … };`. Every
  connection pays for the slot. Pointers are twice as large on a computer, so a handler can fit on the
  chip and still fail this check in `cargo test`.
- **`cannot serve a route`.** An argument is not an extractor, the result is not `IntoReply`, or a
  plain function is missing `sync`.
- **`more Path arguments than the pattern has captures`.** Compare the arguments with the pattern.
- **A slow handler.** Handlers have no time limit, and a client that leaves does not cancel them. Put a
  timeout around anything that can hang.
