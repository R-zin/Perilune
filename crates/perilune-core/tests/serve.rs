//! Whole connections over the host transport.

use perilune_core::host::{self, End, Script};
use perilune_core::{
    Html, IoError, Json, Path, Phase, Query, Reply, Req, State, StatusCode, Text, routes,
};
use serde::{Deserialize, Serialize};

struct App {
    name: &'static str,
}
static APP: App = App { name: "moon" };

#[derive(Serialize, Deserialize)]
struct Point {
    x: i32,
    label: heapless::String<16>,
}

#[derive(Deserialize)]
struct Page {
    size: u8,
}

type S = heapless::String<16>;

fn index(_: Req<'_, App>) -> Reply {
    Reply::html("<h1>hi</h1>").with_headers(&[("Cache-Control", "no-cache")])
}
async fn name(State(app): State<App>) -> &'static str {
    app.name
}
async fn echo(Json(mut p): Json<Point>) -> Json<Point> {
    p.x += 1;
    Json(p)
}
async fn two(Path(a): Path<u8>, Path(b): Path<S>) -> Text<String> {
    Text(format!("{a}|{b}"))
}
async fn page(Query(q): Query<Page>) -> Result<Text<u8>, (StatusCode, &'static str)> {
    if q.size > 0 { Ok(Text(q.size)) } else { Err((StatusCode::UNPROCESSABLE_CONTENT, "empty")) }
}
async fn raw(mut req: Req<'_, App>) -> Reply {
    let body = req.body();
    req.scratch_mut()[..body.len()].copy_from_slice(body);
    Reply::scratch("application/octet-stream", body.len())
}
fn info(mut req: Req<'_, App>) -> Reply {
    use std::io::Write;
    let line = format!(
        "{:?} {} {:?} {:?} {:?} {:?}",
        req.method(),
        req.path(),
        req.query(),
        req.host(),
        req.header("X-Tag"),
        req.param(0)
    );
    let mut out = req.scratch_mut();
    out.write_all(line.as_bytes()).unwrap();
    Reply::scratch("text/plain", line.len())
}
async fn lies(_: Req<'_, App>) -> Reply {
    Reply::scratch("text/plain", 5000)
}
async fn large() -> Html<String> {
    Html("x".repeat(2000))
}
async fn asset() -> Reply {
    static BIG: [u8; 10_000] = [b'z'; 10_000];
    Reply::bytes("text/plain", &BIG)
}
async fn seven(
    _: State<App>,
    _: State<App>,
    Path(a): Path<u8>,
    Path(b): Path<u8>,
    Path(c): Path<u8>,
    Path(d): Path<u8>,
) -> Text<u32> {
    Text([a, b, c, d].map(u32::from).iter().sum())
}
async fn nothing() {}

routes! {
    static ROUTES: App [512] = {
        GET "/" => sync index,
        GET "/name" => name,
        POST "/name" => nothing,
        POST "/echo" => echo,
        GET "/two/{a}/x/{b}" => two,
        GET "/page" => page,
        PUT "/raw" => raw,
        GET "/info/{any}" => sync info,
        GET "/lies" => lies,
        GET "/large" => large,
        GET "/asset" => asset,
        GET "/{a}/{b}/{c}/{d}" => seven,
        DELETE "/name" => nothing
    };
}

fn request(line: &str, rest: &str) -> String {
    format!("{line} HTTP/1.1\r\nHost: a\r\n{rest}\r\n")
}

fn exchange(input: &str) -> (host::Run, String) {
    let run = host::serve(ROUTES, &APP, input.as_bytes());
    let text = String::from_utf8(run.output.clone()).unwrap();
    (run, text)
}

/// Status and body of a single response.
fn get(line: &str) -> (u16, String) {
    let (_, text) = exchange(&request(line, ""));
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), body.into())
}

fn post_json(body: &str) -> String {
    let headers = format!(
        "Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n",
        body.len()
    );
    exchange(&(request("POST /echo", &headers) + body)).1
}

#[test]
fn head_and_body_go_out_in_one_commit() {
    let (run, text) = exchange(&request("GET /", ""));
    assert_eq!(
        text,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 11\r\n\
         Cache-Control: no-cache\r\n\r\n<h1>hi</h1>"
    );
    assert_eq!(run.commits, [text.len()]);
    assert_eq!((run.stats.responses, run.stats.split), (1, 0));
    assert_eq!(run.end, End::Closed);
}

#[test]
fn extractors() {
    assert_eq!(get("GET /name"), (200, "moon".into()));
    assert_eq!(get("GET /two/7/x/a%20%C3%A9"), (200, "7|a é".into()));
    assert_eq!(get("GET /two/256/x/a").0, 400);
    assert_eq!(get("GET /two/1/x/%zz").0, 400);
    assert_eq!(get("GET /two/1/x/12345678901234567").0, 400);
    assert_eq!(get("GET /page?size=9"), (200, "9".into()));
    assert_eq!(get("GET /page?size=0"), (422, "empty".into()));
    assert_eq!(get("GET /page").0, 400);
    assert_eq!(get("GET /1/2/3/4"), (200, "10".into()));
}

#[test]
fn json_round_trip() {
    let text = post_json(r#"{"x":1,"label":"a\"\u0062\n"}"#);
    assert!(text.contains("Content-Type: application/json\r\n"), "{text}");
    assert!(text.ends_with(r#"{"x":2,"label":"a\"b\n"}"#), "{text}");
    for bad in ["", "{", r#"{"x":1}"#, r#"{"x":1,"label":""} x"#, r#"{"x":"1","label":""}"#] {
        assert!(post_json(bad).starts_with("HTTP/1.1 400 "), "{bad}");
    }
    let form = "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 2\r\n";
    assert!(exchange(&(request("POST /echo", form) + "{}")).1.starts_with("HTTP/1.1 415 "));
}

#[test]
fn routing_errors() {
    assert_eq!(get("GET /none").0, 404);
    assert_eq!(get("GET /name/").0, 404);
    let (_, text) = exchange(&request("PUT /name", ""));
    assert!(text.starts_with("HTTP/1.1 405 "));
    assert!(text.contains("\r\nAllow: GET, HEAD, POST, DELETE\r\n"), "{text}");
    let (_, text) = exchange(&request("GET /echo", ""));
    assert!(text.contains("\r\nAllow: POST\r\n"), "{text}");
}

#[test]
fn head_requests_use_the_get_route() {
    let (_, text) = exchange(&request("HEAD /name", ""));
    assert!(text.starts_with("HTTP/1.1 200 "));
    assert!(text.contains("Content-Length: 4\r\n"));
    assert!(text.ends_with("\r\n\r\n"));
}

#[test]
fn the_whole_request_is_visible() {
    let req = "GET http://real:81/info/a%2Fb?q=1 HTTP/1.1\r\nHost: decoy\r\nx-tag: \t t \r\n\r\n";
    let (_, text) = exchange(req);
    assert!(
        text.ends_with(r#"Get /info/a%2Fb Some("q=1") Some("real:81") Some("t") Some("a%2Fb")"#),
        "{text}"
    );
}

#[test]
fn bodies_that_do_not_fit_the_scratch_buffer_are_500() {
    assert_eq!(get("GET /lies"), (500, "".into()));
    assert_eq!(get("GET /large"), (500, "".into()));
}

#[test]
fn keep_alive_and_pipelining() {
    let body = "Content-Length: 3\r\n";
    let input = request("GET /name", "")
        + &request("PUT /raw", body)
        + "abc"
        + &request("GET /name", "Connection: close\r\n")
        + &request("GET /name", "");
    let (run, text) = exchange(&input);
    assert_eq!(run.stats.responses, 3, "nothing is served after close");
    assert_eq!(run.stats.split, 0);
    assert_eq!(text.matches("Connection: close\r\n").count(), 1);
    assert!(text.contains("\r\n\r\nabcHTTP/1.1 200 OK"));

    // The outcome does not depend on how the stream is cut into reads.
    for split in 0..=input.len() {
        let (a, b) = input.as_bytes().split_at(split);
        let mut s = Script::new([a, b]);
        host::run(&mut s, ROUTES, &APP);
        assert_eq!(s.output, run.output, "split at {split}");
    }
    let mut s = Script::new(input.bytes().map(|b| [b]));
    host::run(&mut s, ROUTES, &APP);
    assert_eq!(s.output, run.output);
}

#[test]
fn http10_clients() {
    let (_, text) = exchange("GET /name HTTP/1.0\r\n\r\n");
    assert!(text.contains("\r\nConnection: close\r\n"));
    let (run, text) = exchange(&"GET /name HTTP/1.0\r\nConnection: keep-alive\r\n\r\n".repeat(2));
    assert_eq!(run.stats.responses, 2);
    assert_eq!(text.matches("\r\nConnection: keep-alive\r\n").count(), 2);
}

#[test]
fn a_wrapped_ring_takes_two_commits_and_is_counted() {
    let input = request("GET /name", "");
    let whole = host::serve(ROUTES, &APP, input.as_bytes()).output;
    for room in 1..whole.len() {
        // `room` bytes are free before the end of the ring, plenty after it.
        let mut s = Script::new([input.as_bytes()]);
        s.ack_on_read = false;
        s.tx_pending = 100;
        s.tx_read_at = s.tx_capacity - 100 - room;
        let stats = host::run(&mut s, ROUTES, &APP);
        assert_eq!(s.output, whole);
        assert_eq!(s.commits, [room, whole.len() - room]);
        assert_eq!(stats.split, 1);
    }
}

#[test]
fn a_response_larger_than_the_ring_fills_each_commit() {
    let mut s = Script::new([request("GET /asset", "").as_bytes()]);
    let stats = host::run(&mut s, ROUTES, &APP);
    assert!(s.output.ends_with(&[b'z'; 10_000]));
    assert_eq!(s.commits, [5808, s.output.len() - 5808]);
    assert_eq!(stats.split, 1);
}

#[test]
fn refusals_close_the_connection() {
    for (input, code) in [
        ("BAD\r\n".to_string(), 400),
        (request("GET /", "Transfer-Encoding: chunked\r\n"), 411),
        (request("PUT /raw", "Content-Length: 1025\r\n"), 413),
        (format!("GET /{}", "a".repeat(600)), 414),
        (request("GET /", "Expect: tea\r\n"), 417),
        (request("GET /", &"X: y\r\n".repeat(40)), 431),
        (request("BREW /", ""), 501),
        ("GET / HTTP/3.0\r\n".to_string(), 505),
    ] {
        let (run, text) = exchange(&(input + &request("GET /name", "")));
        assert!(text.starts_with(&format!("HTTP/1.1 {code} ")), "{code}: {text}");
        assert!(text.contains("\r\nConnection: close\r\n"));
        assert_eq!(run.stats.responses, 1, "{code}");
        assert_eq!(run.end, End::Closed);
    }
}

#[test]
fn a_body_must_fit_the_request_buffer_next_to_its_head() {
    let head = request("PUT /raw", "Content-Length: 900\r\n");
    let (mut buf, mut scratch) = ([0; 512], [0; 1024]);
    let mut s = Script::new([head.as_bytes()]);
    let limits = perilune_core::Limits::DEFAULT;
    host::block_on(perilune_core::serve_connection(
        &mut s,
        ROUTES,
        &APP,
        &limits,
        &mut buf,
        &mut scratch,
    ));
    assert!(s.output.starts_with(b"HTTP/1.1 413 "));
}

#[test]
fn an_empty_request_buffer_is_an_error_and_not_a_hang() {
    let mut s = Script::new([request("GET /", "")]);
    let limits = perilune_core::Limits::DEFAULT;
    host::block_on(perilune_core::serve_connection(
        &mut s,
        ROUTES,
        &APP,
        &limits,
        &mut [],
        &mut [],
    ));
    assert!(s.output.starts_with(b"HTTP/1.1 500 "));
}

#[test]
fn continue_is_sent_only_while_the_body_is_missing() {
    let head = request("PUT /raw", "Expect: 100-continue\r\nContent-Length: 2\r\n");
    let mut s = Script::new([head.clone(), "ok".into()]);
    host::run(&mut s, ROUTES, &APP);
    assert!(s.output.starts_with(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"));
    let (_, text) = exchange(&(head + "ok"));
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
}

#[test]
fn deadlines() {
    let timed_out = |input: &str| {
        let mut s = Script::new([input]);
        s.after_input = IoError::TimedOut;
        host::run(&mut s, ROUTES, &APP);
        (String::from_utf8(s.output).unwrap(), s.phases, s.end.unwrap())
    };
    // A client that says nothing gets nothing.
    assert_eq!(timed_out(""), (String::new(), vec![Phase::Head], End::Closed));
    // A half-sent head or body is answered with 408.
    assert!(timed_out("GET / HT").0.starts_with("HTTP/1.1 408 "));
    let part = request("PUT /raw", "Content-Length: 9\r\n") + "abc";
    let (text, phases, _) = timed_out(&part);
    assert!(text.starts_with("HTTP/1.1 408 "));
    assert!(phases.contains(&Phase::Body { len: 6 }));
    // After a response, silence is idle time, not a failed request.
    let (text, phases, end) = timed_out(&request("GET /name", ""));
    assert!(text.ends_with("moon"));
    assert_eq!(
        phases,
        [Phase::Head, Phase::Handler, Phase::Write { len: text.len() }, Phase::Idle]
    );
    assert_eq!(end, End::Closed);
}

#[test]
fn the_head_deadline_starts_with_the_first_byte_of_the_next_request() {
    let mut s = Script::new([request("GET /name", ""), "G".into(), "ET /".into()]);
    host::run(&mut s, ROUTES, &APP);
    assert_eq!(s.phases[3..], [Phase::Idle, Phase::Head]);
    assert_eq!(s.end, Some(End::Aborted), "the peer left in the middle of a request");
}
