//! Incremental HTTP/1.1 request-head parser with fixed limits.
//!
//! The parser reads the connection's request buffer in place and keeps only
//! offsets into it. It is strict on purpose: anything two implementations could
//! read differently is refused, because that is what request smuggling needs.
//!
//! The outcome depends only on the bytes, never on how they were split into
//! reads.

use core::ops::Range;

use crate::reply::StatusCode;
use crate::request::Method;

/// Upper bounds for one request. The request buffer bounds head and body too;
/// the smaller limit wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Longest request line, without its CRLF. Beyond it: 414.
    pub request_line: usize,
    /// Most header lines. Beyond it: 431.
    pub headers: usize,
    /// Longest head, from the first byte to the blank line inclusive. Beyond it: 431.
    pub head_bytes: usize,
    /// Largest `Content-Length`. Beyond it: 413.
    pub body_bytes: usize,
}

impl Limits {
    /// 512-byte request line, 32 headers, 2 KiB head, 1 KiB body.
    pub const DEFAULT: Self =
        Self { request_line: 512, headers: 32, head_bytes: 2048, body_bytes: 1024 };
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Why a request head was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// The syntax is wrong, including a bare CR or LF.
    Syntax,
    /// `Host` is missing on HTTP/1.1, repeated, or malformed.
    Host,
    /// Repeated or malformed `Content-Length`, or one next to `Transfer-Encoding`.
    AmbiguousLength,
    /// `Transfer-Encoding: chunked`. Perilune asks for a `Content-Length` instead.
    LengthRequired,
    /// `Content-Length` is over the limit.
    BodyTooLarge,
    /// The request line is over the limit.
    RequestLineTooLong,
    /// Too many headers, or the head is over the limit.
    HeadTooLarge,
    /// An `Expect` value other than `100-continue`.
    Expectation,
    /// A well-formed method or transfer coding that Perilune does not have.
    NotImplemented,
    /// Not HTTP/1.x.
    Version,
}

impl ParseError {
    /// The status to answer with.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Syntax | Self::Host | Self::AmbiguousLength => StatusCode::BAD_REQUEST,
            Self::LengthRequired => StatusCode::LENGTH_REQUIRED,
            Self::BodyTooLarge => StatusCode::CONTENT_TOO_LARGE,
            Self::RequestLineTooLong => StatusCode::URI_TOO_LONG,
            Self::HeadTooLarge => StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
            Self::Expectation => StatusCode::EXPECTATION_FAILED,
            Self::NotImplemented => StatusCode::NOT_IMPLEMENTED,
            Self::Version => StatusCode::HTTP_VERSION_NOT_SUPPORTED,
        }
    }
}

/// A complete, validated request head. Ranges index the parsed buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// Request method.
    pub method: Method,
    /// True for HTTP/1.1 and later 1.x, false for HTTP/1.0.
    pub http11: bool,
    /// Path without the query. Empty means `/`.
    pub path: Range<usize>,
    /// Query without the `?`.
    pub query: Option<Range<usize>>,
    /// Host and port of an absolute-form target.
    pub authority: Option<Range<usize>>,
    /// The header lines, each ending in CRLF, without the blank line.
    pub headers: Range<usize>,
    /// Length of the head; the body starts here.
    pub len: usize,
    /// Body length. 0 when the client sent no `Content-Length`.
    pub content_length: usize,
    /// Whether the client allows another request on this connection.
    pub keep_alive: bool,
    /// Whether the client waits for `100 Continue`.
    pub expect_continue: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Before the request line. `skipped` is set after one leading blank line.
    RequestLine {
        skipped: bool,
    },
    Headers,
}

/// Parses one request head. Create a new one for each request.
#[derive(Debug, Clone)]
pub struct HeadParser {
    limits: Limits,
    stage: Stage,
    /// Next byte to look at.
    pos: usize,
    /// Start of the current line.
    line: usize,
    count: usize,
    head: Head,
    length: Option<usize>,
    chunked: bool,
    hosts: u8,
    close: bool,
    keep: bool,
}

const fn is_token(b: u8) -> bool {
    matches!(b, b'!' | b'#'..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'^'..=b'z' | b'|' | b'~')
        || b.is_ascii_alphanumeric()
}

fn token(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(|&b| is_token(b))
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t'] = s {
        s = rest;
    }
    s
}

fn find(s: &[u8], byte: u8) -> Option<usize> {
    s.iter().position(|&b| b == byte)
}

/// Splits validated header lines into names and trimmed values.
pub(crate) fn header_lines(mut raw: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    core::iter::from_fn(move || {
        let end = find(raw, b'\r')?;
        let line = &raw[..end];
        raw = raw.get(end + 2..).unwrap_or(&[]);
        let colon = find(line, b':')?;
        Some((&line[..colon], trim(&line[colon + 1..])))
    })
}

fn valid_host(host: &[u8]) -> bool {
    host.iter().all(|&b| {
        b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b':' | b'[' | b']' | b'%')
            || matches!(b, b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b';' | b'=')
    })
}

fn method(name: &[u8]) -> Result<Method, ParseError> {
    match Method::ALL.into_iter().find(|m| m.as_str().as_bytes() == name) {
        Some(m) => Ok(m),
        None if token(name) => Err(ParseError::NotImplemented),
        None => Err(ParseError::Syntax),
    }
}

impl HeadParser {
    /// A parser for the next request.
    pub const fn new(limits: Limits) -> Self {
        Self {
            limits,
            stage: Stage::RequestLine { skipped: false },
            pos: 0,
            line: 0,
            count: 0,
            head: Head {
                method: Method::Get,
                http11: true,
                path: 0..0,
                query: None,
                authority: None,
                headers: 0..0,
                len: 0,
                content_length: 0,
                keep_alive: false,
                expect_continue: false,
            },
            length: None,
            chunked: false,
            hosts: 0,
            close: false,
            keep: false,
        }
    }

    /// Continues with `buf`, which holds everything received since the start of
    /// this request, including the bytes of earlier calls. Returns `None` when
    /// more input is needed.
    ///
    /// Do not call it again after it returned a head or an error.
    pub fn advance(&mut self, buf: &[u8]) -> Result<Option<Head>, ParseError> {
        while let Some(&b) = buf.get(self.pos) {
            let in_line = self.pos - self.line;
            let after_cr = in_line > 0 && buf[self.pos - 1] == b'\r';
            match b {
                b'\n' if after_cr => {
                    let line = self.line..self.pos - 1;
                    self.pos += 1;
                    self.line = self.pos;
                    if self.end_line(buf, line)? {
                        return self.finish().map(Some);
                    }
                }
                _ if after_cr || b == b'\n' => return Err(ParseError::Syntax),
                _ => {
                    let first = matches!(self.stage, Stage::RequestLine { .. });
                    if first && b != b'\r' && in_line >= self.limits.request_line {
                        return Err(ParseError::RequestLineTooLong);
                    }
                    self.pos += 1;
                }
            }
            // The head did not end within the limit, so it cannot fit.
            if self.pos >= self.limits.head_bytes {
                return Err(match self.stage {
                    Stage::RequestLine { .. } => ParseError::RequestLineTooLong,
                    Stage::Headers => ParseError::HeadTooLarge,
                });
            }
        }
        Ok(None)
    }

    /// Handles one line. True at the end of the head.
    fn end_line(&mut self, buf: &[u8], line: Range<usize>) -> Result<bool, ParseError> {
        match self.stage {
            Stage::RequestLine { skipped } if line.is_empty() => {
                // RFC 9112 2.2: ignore one empty line before the request line.
                if skipped {
                    return Err(ParseError::Syntax);
                }
                self.stage = Stage::RequestLine { skipped: true };
            }
            Stage::RequestLine { .. } => {
                self.request_line(buf, line)?;
                self.stage = Stage::Headers;
                self.head.headers = self.pos..self.pos;
            }
            Stage::Headers if line.is_empty() => {
                self.head.len = self.pos;
                return Ok(true);
            }
            Stage::Headers => {
                self.count += 1;
                if self.count > self.limits.headers {
                    return Err(ParseError::HeadTooLarge);
                }
                self.header(&buf[line])?;
                self.head.headers.end = self.pos;
            }
        }
        Ok(false)
    }

    fn request_line(&mut self, buf: &[u8], line: Range<usize>) -> Result<(), ParseError> {
        let bytes = &buf[line.clone()];
        let sp1 = find(bytes, b' ').ok_or(ParseError::Syntax)?;
        let sp2 = sp1 + 1 + find(&bytes[sp1 + 1..], b' ').ok_or(ParseError::Syntax)?;

        let http11 = match &bytes[sp2 + 1..] {
            b"HTTP/1.0" => false,
            [b'H', b'T', b'T', b'P', b'/', major, b'.', minor]
                if major.is_ascii_digit() && minor.is_ascii_digit() =>
            {
                if *major != b'1' {
                    return Err(ParseError::Version);
                }
                true
            }
            _ => return Err(ParseError::Syntax),
        };
        self.head.http11 = http11;
        self.head.method = method(&bytes[..sp1])?;
        self.target(buf, line.start + sp1 + 1..line.start + sp2)
    }

    fn target(&mut self, buf: &[u8], mut range: Range<usize>) -> Result<(), ParseError> {
        let target = &buf[range.clone()];
        if !target.iter().all(|&b| matches!(b, 0x21..=0x7e) && b != b'#') {
            return Err(ParseError::Syntax);
        }
        if target == b"*" && self.head.method == Method::Options {
            self.head.path = range;
            return Ok(());
        }
        if target.first() != Some(&b'/') {
            // Absolute form. Servers must accept it (RFC 9112 3.2.2).
            let scheme = [&b"http://"[..], b"https://"]
                .into_iter()
                .find(|s| target.get(..s.len()).is_some_and(|t| t.eq_ignore_ascii_case(s)))
                .ok_or(ParseError::Syntax)?
                .len();
            let rest = &target[scheme..];
            let end = rest.iter().position(|&b| matches!(b, b'/' | b'?')).unwrap_or(rest.len());
            if end == 0 || !valid_host(&rest[..end]) {
                return Err(ParseError::Syntax);
            }
            let start = range.start + scheme;
            self.head.authority = Some(start..start + end);
            range.start = start + end;
        }
        let path = &buf[range.clone()];
        self.head.path = match find(path, b'?') {
            Some(q) => {
                self.head.query = Some(range.start + q + 1..range.end);
                range.start..range.start + q
            }
            None => range,
        };
        Ok(())
    }

    fn header(&mut self, line: &[u8]) -> Result<(), ParseError> {
        // A folded line starts with white space, which is no token character,
        // and so does a name with a space before the colon end in one.
        let colon = find(line, b':').ok_or(ParseError::Syntax)?;
        let (name, value) = (&line[..colon], trim(&line[colon + 1..]));
        if !token(name) || !value.iter().all(|&b| b == b'\t' || (b >= 0x20 && b != 0x7f)) {
            return Err(ParseError::Syntax);
        }
        if name.eq_ignore_ascii_case(b"content-length") {
            if self.length.is_some() || value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
                return Err(ParseError::AmbiguousLength);
            }
            // Saturates: any value that large is over every limit.
            self.length =
                Some(value.iter().fold(0usize, |n, &d| {
                    n.saturating_mul(10).saturating_add((d - b'0') as usize)
                }));
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
            if self.chunked || !value.eq_ignore_ascii_case(b"chunked") {
                return Err(ParseError::NotImplemented);
            }
            self.chunked = true;
        } else if name.eq_ignore_ascii_case(b"host") {
            if self.hosts > 0 || !valid_host(value) {
                return Err(ParseError::Host);
            }
            self.hosts = 1;
        } else if name.eq_ignore_ascii_case(b"connection") {
            for option in value.split(|&b| b == b',').map(trim) {
                self.close |= option.eq_ignore_ascii_case(b"close");
                self.keep |= option.eq_ignore_ascii_case(b"keep-alive");
            }
        } else if name.eq_ignore_ascii_case(b"expect") {
            if !value.eq_ignore_ascii_case(b"100-continue") {
                return Err(ParseError::Expectation);
            }
            self.head.expect_continue = true;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Head, ParseError> {
        let http11 = self.head.http11;
        if self.chunked && (self.length.is_some() || !http11) {
            return Err(ParseError::AmbiguousLength);
        }
        if http11 && self.hosts == 0 {
            return Err(ParseError::Host);
        }
        if self.chunked {
            return Err(ParseError::LengthRequired);
        }
        let length = self.length.unwrap_or(0);
        if length > self.limits.body_bytes {
            return Err(ParseError::BodyTooLarge);
        }
        self.head.content_length = length;
        self.head.keep_alive = !self.close && (http11 || self.keep);
        self.head.expect_continue &= http11;
        Ok(self.head.clone())
    }
}
