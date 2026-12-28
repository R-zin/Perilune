//! Every limit at its edge, every refusal, and split reads at every byte.

use perilune_core::parse::{Head, HeadParser, ParseError};
use perilune_core::{Limits, Method};

/// Parses with the input split at each position, and byte by byte, and checks
/// that the outcome never changes.
fn parse_with(limits: Limits, input: &[u8]) -> Result<Option<Head>, ParseError> {
    let whole = HeadParser::new(limits).advance(input);
    let feed = |ends: &mut dyn Iterator<Item = usize>| {
        let mut p = HeadParser::new(limits);
        for end in ends {
            match p.advance(&input[..end]) {
                Ok(None) => {}
                done => return done,
            }
        }
        Ok(None)
    };
    for split in 0..=input.len() {
        assert_eq!(feed(&mut [split, input.len()].into_iter()), whole, "split at {split}");
    }
    assert_eq!(feed(&mut (0..=input.len())), whole, "byte by byte");
    whole
}

fn parse(input: &str) -> Result<Option<Head>, ParseError> {
    parse_with(Limits::DEFAULT, input.as_bytes())
}

fn ok(input: &str) -> Head {
    parse(input).unwrap().expect("complete")
}

/// A request with these extra header lines.
fn with(headers: &str) -> Result<Option<Head>, ParseError> {
    parse(&format!("POST / HTTP/1.1\r\nHost: a\r\n{headers}\r\n"))
}

#[test]
fn a_browser_request() {
    let text = "GET /api/x?a=1&b HTTP/1.1\r\nHost: 192.168.4.1:80\r\nConnection: keep-alive\r\n\
        Accept: */*;q=0.8\r\nX-Empty:\r\nCookie: a=b; c=\"d\"\r\n\r\nrest";
    let h = ok(text);
    assert_eq!((h.method, h.http11, h.keep_alive), (Method::Get, true, true));
    assert_eq!(&text[h.path], "/api/x");
    assert_eq!(&text[h.query.unwrap()], "a=1&b");
    assert!(text[h.headers.clone()].starts_with("Host:"));
    assert!(text[h.headers].ends_with("\"d\"\r\n"));
    assert_eq!(&text[h.len..], "rest");
}

#[test]
fn incomplete_heads_wait_for_more() {
    let text = "GET / HTTP/1.1\r\nHost: a\r\n\r\n";
    for end in 0..text.len() {
        assert_eq!(parse(&text[..end]), Ok(None), "{end}");
    }
    ok(text);
}

#[test]
fn request_line_syntax() {
    use ParseError::*;
    for (line, want) in [
        ("GET  / HTTP/1.1", Syntax),
        ("GET /", Syntax),
        ("GET / ", Syntax),
        ("GET / HTTP/1.1 ", Syntax),
        (" GET / HTTP/1.1", Syntax),
        ("GET / http/1.1", Syntax),
        ("GET / HTTP/11", Syntax),
        ("GET / HTTP/1.x", Syntax),
        ("GET / HTTP/2.0", Version),
        ("GET / HTTP/0.9", Version),
        ("GET /a b HTTP/1.1", Syntax),
        ("GET /a#b HTTP/1.1", Syntax),
        ("GET /\u{e9} HTTP/1.1", Syntax),
        ("GET /\x01 HTTP/1.1", Syntax),
        ("GET a HTTP/1.1", Syntax),
        ("GET * HTTP/1.1", Syntax),
        ("GET ftp://a/ HTTP/1.1", Syntax),
        ("GET http:///a HTTP/1.1", Syntax),
        ("GET http://u@a/ HTTP/1.1", Syntax),
        ("CONNECT a:80 HTTP/1.1", NotImplemented),
        ("get / HTTP/1.1", NotImplemented),
        ("G@T / HTTP/1.1", Syntax),
    ] {
        assert_eq!(parse(&format!("{line}\r\nHost: a\r\n\r\n")), Err(want), "{line:?}");
    }
}

#[test]
fn absolute_and_asterisk_targets() {
    let t = "GET HTTP://a.local:80/p?q HTTP/1.1\r\nHost: b\r\n\r\n";
    let h = ok(t);
    assert_eq!(&t[h.authority.unwrap()], "a.local:80");
    assert_eq!((&t[h.path], &t[h.query.unwrap()]), ("/p", "q"));

    for (t, query) in [
        ("GET http://a HTTP/1.1\r\nHost: a\r\n\r\n", None),
        ("GET http://a?q HTTP/1.1\r\nHost: a\r\n\r\n", Some("q")),
    ] {
        let h = ok(t);
        assert!(h.path.is_empty());
        assert_eq!(h.query.map(|r| &t[r]), query);
    }
    let t = "OPTIONS * HTTP/1.1\r\nHost: a\r\n\r\n";
    assert_eq!(&t[ok(t).path], "*");
}

#[test]
fn line_endings_are_strict() {
    for text in [
        "GET / HTTP/1.1\nHost: a\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: a\n\r\n",
        "GET / HTTP/1.1\r\nHost: a\r\n\n",
        "GET / HTTP/1.1\r\nHost: a\r\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: a\r\nX: a\rb\r\n\r\n",
        "\n",
        "\r\r\n",
        "\r\n\r\n",
    ] {
        assert_eq!(parse(text), Err(ParseError::Syntax), "{text:?}");
    }
    // One blank line before the request line is allowed.
    ok("\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n");
}

#[test]
fn header_syntax() {
    for line in [
        " folded: x",
        "\tfolded",
        "Name : x",
        "Na me: x",
        ": x",
        "NoColon",
        "X: a\x00b",
        "X: a\x7fb",
        "X\u{e9}: a",
    ] {
        assert_eq!(with(&format!("{line}\r\n")), Err(ParseError::Syntax), "{line:?}");
    }
    with("X: a\tb \u{e9}\r\n").unwrap();
}

#[test]
fn ambiguous_framing_is_refused() {
    use ParseError::*;
    for (headers, want) in [
        ("Content-Length: 1\r\nContent-Length: 2\r\n", AmbiguousLength),
        ("Content-Length: 1\r\nContent-Length: 1\r\n", AmbiguousLength),
        ("Content-Length: 1, 1\r\n", AmbiguousLength),
        ("Content-Length: +1\r\n", AmbiguousLength),
        ("Content-Length: -1\r\n", AmbiguousLength),
        ("Content-Length: 0x1\r\n", AmbiguousLength),
        ("Content-Length: 1 1\r\n", AmbiguousLength),
        ("Content-Length:\r\n", AmbiguousLength),
        ("Content-Length: 1\r\nTransfer-Encoding: chunked\r\n", AmbiguousLength),
        ("Transfer-Encoding: chunked\r\nContent-Length: 1\r\n", AmbiguousLength),
        ("Transfer-Encoding: chunked\r\n", LengthRequired),
        ("Transfer-Encoding: Chunked\r\n", LengthRequired),
        ("Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n", NotImplemented),
        ("Transfer-Encoding: gzip, chunked\r\n", NotImplemented),
        ("Transfer-Encoding: \x0bchunked\r\n", Syntax),
        ("Content-Length : 1\r\n", Syntax),
    ] {
        assert_eq!(with(headers), Err(want), "{headers:?}");
    }
    assert_eq!(
        parse("POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n"),
        Err(AmbiguousLength)
    );
    assert_eq!(with("Content-Length:  007 \r\n").unwrap().unwrap().content_length, 7);
}

#[test]
fn host_rules() {
    for text in [
        "GET / HTTP/1.1\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: a\r\nHost: a\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: a, b\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: a/b\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: u@a\r\n\r\n",
        "GET / HTTP/1.0\r\nHost: a\r\nHost: b\r\n\r\n",
    ] {
        assert_eq!(parse(text), Err(ParseError::Host), "{text:?}");
    }
    ok("GET / HTTP/1.0\r\n\r\n");
    ok("GET / HTTP/1.1\r\nHost:\r\n\r\n");
    ok("GET / HTTP/1.1\r\nHost: [fe80::1%25en0]:80\r\n\r\n");
}

#[test]
fn keep_alive_rules() {
    for (version, connection, want) in [
        ("1.1", "", true),
        ("1.1", "Connection: close\r\n", false),
        ("1.1", "Connection: keep-alive, CLOSE\r\n", false),
        ("1.1", "Connection: Upgrade\r\nConnection: close\r\n", false),
        ("1.1", "Connection: closed\r\n", true),
        ("1.0", "", false),
        ("1.0", "Connection: Keep-Alive\r\n", true),
        ("1.0", "Connection: keep-alive, close\r\n", false),
        ("1.9", "", true),
    ] {
        let h = ok(&format!("GET / HTTP/{version}\r\nHost: a\r\n{connection}\r\n"));
        assert_eq!(h.keep_alive, want, "{version} {connection:?}");
    }
}

#[test]
fn expectations() {
    assert!(with("Expect: 100-Continue\r\n").unwrap().unwrap().expect_continue);
    assert!(!ok("POST / HTTP/1.0\r\nExpect: 100-continue\r\n\r\n").expect_continue);
    assert_eq!(with("Expect: tea\r\n"), Err(ParseError::Expectation));
}

#[test]
fn request_line_limit() {
    let line = |n: usize| {
        let path = "a".repeat(n - "GET / HTTP/1.1".len());
        format!("GET /{path} HTTP/1.1\r\nHost: a\r\n\r\n")
    };
    assert_eq!(Limits::DEFAULT.request_line, 512);
    ok(&line(512));
    assert_eq!(parse(&line(513)), Err(ParseError::RequestLineTooLong));
    // Refused as soon as the limit is passed, without waiting for a line end.
    assert_eq!(parse(&"A".repeat(512)), Ok(None));
    assert_eq!(parse(&"A".repeat(513)), Err(ParseError::RequestLineTooLong));
}

#[test]
fn header_count_limit() {
    let request =
        |n: usize| format!("GET / HTTP/1.1\r\nHost: a\r\n{}\r\n", "X: y\r\n".repeat(n - 1));
    assert_eq!(Limits::DEFAULT.headers, 32);
    ok(&request(32));
    assert_eq!(parse(&request(33)), Err(ParseError::HeadTooLarge));
}

#[test]
fn head_size_limit() {
    let request = |n: usize| {
        let fixed = "GET / HTTP/1.1\r\nHost: a\r\nX: \r\n\r\n".len();
        format!("GET / HTTP/1.1\r\nHost: a\r\nX: {}\r\n\r\n", "y".repeat(n - fixed))
    };
    assert_eq!(Limits::DEFAULT.head_bytes, 2048);
    assert_eq!(ok(&request(2048)).len, 2048);
    assert_eq!(parse(&request(2049)), Err(ParseError::HeadTooLarge));
    // A head limit below the request-line limit still ends the request line.
    let small = Limits { head_bytes: 16, ..Limits::DEFAULT };
    assert_eq!(parse_with(small, &[b'A'; 16]), Err(ParseError::RequestLineTooLong));
}

#[test]
fn body_limit() {
    assert_eq!(Limits::DEFAULT.body_bytes, 1024);
    assert_eq!(with("Content-Length: 1024\r\n").unwrap().unwrap().content_length, 1024);
    for n in ["1025", "4294967296", "18446744073709551616", "99999999999999999999999999"] {
        assert_eq!(with(&format!("Content-Length: {n}\r\n")), Err(ParseError::BodyTooLarge));
    }
}

#[test]
fn every_error_has_a_client_or_server_status() {
    use ParseError::*;
    let statuses = [
        (Syntax, 400),
        (Host, 400),
        (AmbiguousLength, 400),
        (LengthRequired, 411),
        (BodyTooLarge, 413),
        (RequestLineTooLong, 414),
        (HeadTooLarge, 431),
        (Expectation, 417),
        (NotImplemented, 501),
        (Version, 505),
    ];
    for (e, code) in statuses {
        assert_eq!(e.status().0, code);
        assert!(!e.status().reason().is_empty());
    }
}
