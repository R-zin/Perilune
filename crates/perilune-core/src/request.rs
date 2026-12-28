use crate::parse::{Head, header_lines};
use crate::router::Params;

/// Request methods Perilune routes. Any other method gets 501.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(missing_docs)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Patch,
    Options,
}

impl Method {
    pub(crate) const ALL: [Method; 7] = [
        Method::Get,
        Method::Head,
        Method::Post,
        Method::Put,
        Method::Delete,
        Method::Patch,
        Method::Options,
    ];

    /// The method as it appears on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            Method::Patch => "PATCH",
            Method::Options => "OPTIONS",
        }
    }

    pub(crate) const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// One request, borrowed from the connection's buffers.
///
/// Handlers that only need parsed values should take extractors instead.
pub struct Req<'a, S: 'static> {
    pub(crate) method: Method,
    pub(crate) path: &'a str,
    pub(crate) query: Option<&'a str>,
    pub(crate) authority: Option<&'a str>,
    pub(crate) headers: &'a [u8],
    pub(crate) body: &'a [u8],
    pub(crate) params: Params<'a>,
    pub(crate) state: &'static S,
    pub(crate) scratch: &'a mut [u8],
}

fn text(bytes: &[u8]) -> &str {
    // The parser has already limited the request target to visible ASCII.
    core::str::from_utf8(bytes).unwrap_or("")
}

impl<'a, S: 'static> Req<'a, S> {
    pub(crate) fn new(
        head: &Head,
        buf: &'a [u8],
        state: &'static S,
        scratch: &'a mut [u8],
    ) -> Self {
        let path = text(&buf[head.path.clone()]);
        Self {
            method: head.method,
            path: if path.is_empty() { "/" } else { path },
            query: head.query.clone().map(|r| text(&buf[r])),
            authority: head.authority.clone().map(|r| text(&buf[r])),
            headers: &buf[head.headers.clone()],
            body: &buf[head.len..head.len + head.content_length],
            params: Params::EMPTY,
            state,
            scratch,
        }
    }

    /// The request method. A `HEAD` request that is served by a `GET` route
    /// still reports [`Method::Head`].
    pub fn method(&self) -> Method {
        self.method
    }

    /// The path as sent, before percent-decoding and without the query.
    pub fn path(&self) -> &'a str {
        self.path
    }

    /// The raw query string, without the `?`.
    pub fn query(&self) -> Option<&'a str> {
        self.query
    }

    /// The host the client asked for: the authority of an absolute-form
    /// target, otherwise the `Host` header.
    pub fn host(&self) -> Option<&'a str> {
        self.authority.or_else(|| self.header("host"))
    }

    /// The first header with this name, compared without case. `None` when it
    /// is missing or is not UTF-8.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        self.header_bytes(name).and_then(|v| core::str::from_utf8(v).ok())
    }

    /// Like [`header`](Self::header), but as raw bytes.
    pub fn header_bytes(&self, name: &str) -> Option<&'a [u8]> {
        header_lines(self.headers)
            .find(|(n, _)| n.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, v)| v)
    }

    /// The whole request body.
    pub fn body(&self) -> &'a [u8] {
        self.body
    }

    /// The `index`-th `{capture}` of the route, before percent-decoding.
    pub fn param(&self, index: usize) -> Option<&'a str> {
        self.params.get(index)
    }

    /// The application state given to the server.
    pub fn state(&self) -> &'static S {
        self.state
    }

    /// The connection's scratch buffer. Write a response body here, then
    /// return [`Reply::scratch`](crate::Reply::scratch) with its length.
    pub fn scratch_mut(&mut self) -> &mut [u8] {
        self.scratch
    }
}
