# JSON

`Json<T>` reads a request body and writes a response body through serde, without a heap.

## Complete example

```rust
use perilune::{Json, Path, StatusCode, host, routes};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Level {
    level: u8,
    // Strings need a fixed capacity. A longer one is answered with 400.
    label: heapless::String<16>,
}

async fn set(Path(id): Path<u8>, Json(mut new): Json<Level>) -> Result<Json<Level>, StatusCode> {
    if id > 3 {
        return Err(StatusCode::NOT_FOUND);
    }
    new.level = new.level.min(100);
    Ok(Json(new))
}

routes! {
    static ROUTES: () = {
        PUT "/levels/{id}" => set,
    };
}

fn put(content_type: &str, body: &str) -> String {
    let request = format!(
        "PUT /levels/1 HTTP/1.1\r\nHost: test\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    String::from_utf8(host::serve(ROUTES, &(), request.as_bytes()).output).unwrap()
}

let json = "application/json";
assert!(put(json, r#"{"level":250,"label":"fan"}"#).ends_with(r#"{"level":100,"label":"fan"}"#));
assert!(put(json, r#"{"level":"high"}"#).starts_with("HTTP/1.1 400 "));
assert!(put("text/plain", r#"{"level":1,"label":""}"#).starts_with("HTTP/1.1 415 "));
```

`examples/src/bin/json.rs` is the same idea as firmware, with shared state.

## Expected output

```bash
curl -X PUT http://192.168.1.50/api/levels/2 -H 'Content-Type: application/json' -d '{"level":40}' -i
```

```text
HTTP/1.1 204 No Content
```

```bash
curl http://192.168.1.50/api/levels/2
```

```text
{"level":40}
```

## Cost

The `json` firmware is about 10 KB larger than `hello` on C3 and C6. That is four routes, serde,
`serde-json-core`, `Query` and number parsing together.

A response is serialized into the connection's 1 KB scratch buffer, then copied into the TX buffer
next to its head in one step. A larger response needs a larger `SCRATCH`, for every worker.

## Common mistakes

- **415.** The request has no `Content-Type: application/json`. `curl -d` alone sends a form type. The
  check also makes browsers ask before another site can send JSON to your device.
- **413.** The body is over `Limits::body_bytes`, 1 KB by default, or does not fit the request buffer
  next to its head. Raise both.
- **411.** The client sent a chunked body. Perilune wants a `Content-Length`.
- **500 with an empty body.** The response did not fit the scratch buffer.
- **`&str` fields do not compile.** A handler gets owned values. Use `heapless::String<N>` and enable
  the `serde` feature of `heapless`.
