//! A whole connection never panics, never depends on read splits or on the
//! state of the TX ring, and always produces well-formed responses.
#![no_main]

use libfuzzer_sys::fuzz_target;
use perilune_core::host::{self, Script};
use perilune_core::{Json, Path, Query, Reply, Req, StatusCode, Text, routes};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Data {
    n: Option<i64>,
    f: Option<f32>,
    text: heapless::String<64>,
}

async fn json(Json(d): Json<Data>) -> Json<Data> {
    Json(d)
}
async fn query(Query(d): Query<Data>) -> Json<Data> {
    Json(d)
}
async fn path(Path(a): Path<i16>, Path(b): Path<heapless::String<64>>) -> Text<String> {
    Text(format!("{a}{b}"))
}
fn raw(mut req: Req<'_, ()>) -> Reply {
    let (body, tag) = (req.body(), req.header_bytes("x").unwrap_or(b""));
    // The leading `#` keeps a body from looking like the next response.
    let n = body.len().min(req.scratch_mut().len() - 1);
    req.scratch_mut()[0] = b'#';
    req.scratch_mut()[1..=n].copy_from_slice(&body[..n]);
    // The tag makes the length wrong, sometimes beyond the buffer.
    Reply::scratch("text/plain", 1 + n + tag.len())
}
async fn gone() -> StatusCode {
    StatusCode::NO_CONTENT
}

routes! {
    static ROUTES: () [512] = {
        POST "/j" => json,
        GET "/q" => query,
        GET "/p/{a}/{b}" => path,
        PUT "/r" => sync raw,
        GET "/" => gone,
    };
}

fn run(script: &mut Script) -> Vec<u8> {
    host::run(script, ROUTES, &());
    assert!(script.end.is_some());
    std::mem::take(&mut script.output)
}

fuzz_target!(|data: &[u8]| {
    let Some((&seed, input)) = data.split_first() else { return };
    let output = run(&mut Script::new([input]));

    // An interim 100 depends on what had arrived, so leave those out.
    if !input.windows(6).any(|w| w.eq_ignore_ascii_case(b"expect")) {
        let mut split = Script::new(input.chunks(seed as usize % 97 + 1));
        split.ack_on_read = seed & 1 == 0;
        split.tx_capacity = 200;
        split.tx_pending = seed as usize % 200;
        split.tx_read_at = seed as usize * 7 % 200;
        assert_eq!(run(&mut split), output);
    }

    let mut rest = &output[..];
    while !rest.is_empty() {
        let mut headers = [httparse::EMPTY_HEADER; 16];
        let mut response = httparse::Response::new(&mut headers);
        let Ok(httparse::Status::Complete(len)) = response.parse(rest) else {
            panic!("malformed response: {}", String::from_utf8_lossy(rest))
        };
        let head_len = response.headers.iter().find(|h| h.name == "Content-Length");
        let body: usize =
            head_len.map_or(0, |h| std::str::from_utf8(h.value).unwrap().parse().unwrap());
        rest = &rest[len..];
        // Only a response to HEAD has a length without a body.
        if !rest.is_empty() && !rest.starts_with(b"HTTP/1.1 ") {
            rest = &rest[body..];
        }
    }
});
