use core::fmt::{self, Write};

/// An HTTP status code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusCode(pub u16);

macro_rules! statuses {
    ($($code:literal $name:ident $reason:literal,)*) => {
        #[allow(missing_docs)]
        impl StatusCode {
            $(pub const $name: Self = Self($code);)*

            /// The standard reason phrase, or an empty one.
            pub const fn reason(self) -> &'static str {
                match self.0 { $($code => $reason,)* _ => "" }
            }
        }
    };
}

statuses! {
    200 OK "OK",
    201 CREATED "Created",
    202 ACCEPTED "Accepted",
    204 NO_CONTENT "No Content",
    301 MOVED_PERMANENTLY "Moved Permanently",
    302 FOUND "Found",
    303 SEE_OTHER "See Other",
    304 NOT_MODIFIED "Not Modified",
    307 TEMPORARY_REDIRECT "Temporary Redirect",
    400 BAD_REQUEST "Bad Request",
    401 UNAUTHORIZED "Unauthorized",
    403 FORBIDDEN "Forbidden",
    404 NOT_FOUND "Not Found",
    405 METHOD_NOT_ALLOWED "Method Not Allowed",
    408 REQUEST_TIMEOUT "Request Timeout",
    409 CONFLICT "Conflict",
    411 LENGTH_REQUIRED "Length Required",
    413 CONTENT_TOO_LARGE "Content Too Large",
    414 URI_TOO_LONG "URI Too Long",
    415 UNSUPPORTED_MEDIA_TYPE "Unsupported Media Type",
    417 EXPECTATION_FAILED "Expectation Failed",
    421 MISDIRECTED_REQUEST "Misdirected Request",
    422 UNPROCESSABLE_CONTENT "Unprocessable Content",
    429 TOO_MANY_REQUESTS "Too Many Requests",
    431 REQUEST_HEADER_FIELDS_TOO_LARGE "Request Header Fields Too Large",
    500 INTERNAL_SERVER_ERROR "Internal Server Error",
    501 NOT_IMPLEMENTED "Not Implemented",
    503 SERVICE_UNAVAILABLE "Service Unavailable",
    505 HTTP_VERSION_NOT_SUPPORTED "HTTP Version Not Supported",
}

impl StatusCode {
    pub(crate) const fn allows_body(self) -> bool {
        !matches!(self.0, 100..=199 | 204 | 304)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body {
    Empty,
    Static(&'static [u8]),
    Scratch(usize),
}

/// A finished response, as plain data. One non-generic writer sends every
/// `Reply`, so handlers add no response-writing code of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) content_type: &'static str,
    pub(crate) headers: &'static [(&'static str, &'static str)],
    pub(crate) allow: u8,
    pub(crate) body: Body,
}

impl Reply {
    const fn new(status: StatusCode, content_type: &'static str, body: Body) -> Self {
        Self { status, content_type, headers: &[], allow: 0, body }
    }

    /// A status with an empty body.
    pub const fn status(status: StatusCode) -> Self {
        Self::new(status, "", Body::Empty)
    }

    /// 200 with a body that lives in flash.
    pub const fn bytes(content_type: &'static str, body: &'static [u8]) -> Self {
        Self::new(StatusCode::OK, content_type, Body::Static(body))
    }

    /// 200 with a static HTML page.
    pub const fn html(page: &'static str) -> Self {
        Self::bytes("text/html; charset=utf-8", page.as_bytes())
    }

    /// 200 with static text.
    pub const fn text(text: &'static str) -> Self {
        Self::bytes("text/plain; charset=utf-8", text.as_bytes())
    }

    /// 200 with the first `len` bytes of the scratch buffer. A `len` beyond the
    /// buffer is answered with 500.
    pub const fn scratch(content_type: &'static str, len: usize) -> Self {
        Self::new(StatusCode::OK, content_type, Body::Scratch(len))
    }

    /// Replaces the status.
    pub const fn with_status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }

    /// Adds fixed headers. Do not pass `Content-Length`, `Content-Type`,
    /// `Connection` or `Transfer-Encoding`; the writer owns those.
    pub const fn with_headers(mut self, headers: &'static [(&'static str, &'static str)]) -> Self {
        self.headers = headers;
        self
    }

    pub(crate) const fn with_allow(mut self, methods: u8) -> Self {
        self.allow = methods;
        self
    }
}

/// Anything a handler can return.
pub trait IntoReply {
    /// Builds the reply. A dynamic body goes into `scratch`.
    fn into_reply(self, scratch: &mut [u8]) -> Reply;
}

impl IntoReply for Reply {
    fn into_reply(self, _: &mut [u8]) -> Reply {
        self
    }
}

impl IntoReply for StatusCode {
    fn into_reply(self, _: &mut [u8]) -> Reply {
        Reply::status(self)
    }
}

impl IntoReply for () {
    fn into_reply(self, _: &mut [u8]) -> Reply {
        Reply::status(StatusCode::NO_CONTENT)
    }
}

impl IntoReply for &'static str {
    fn into_reply(self, _: &mut [u8]) -> Reply {
        Reply::text(self)
    }
}

impl<T: IntoReply, E: IntoReply> IntoReply for Result<T, E> {
    fn into_reply(self, scratch: &mut [u8]) -> Reply {
        match self {
            Ok(v) => v.into_reply(scratch),
            Err(e) => e.into_reply(scratch),
        }
    }
}

impl<T: IntoReply> IntoReply for (StatusCode, T) {
    fn into_reply(self, scratch: &mut [u8]) -> Reply {
        let reply = self.1.into_reply(scratch);
        // Keep a 500 that reports a body too large for the scratch buffer.
        if reply.status == StatusCode::INTERNAL_SERVER_ERROR {
            reply
        } else {
            reply.with_status(self.0)
        }
    }
}

/// Formats any [`Display`](fmt::Display) value as `text/plain`.
pub struct Text<T>(pub T);

/// Formats any [`Display`](fmt::Display) value as `text/html`. Nothing is escaped.
pub struct Html<T>(pub T);

struct Cursor<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Write for Cursor<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        self.buf.get_mut(self.len..end).ok_or(fmt::Error)?.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

fn format(content_type: &'static str, value: fmt::Arguments<'_>, scratch: &mut [u8]) -> Reply {
    let mut out = Cursor { buf: scratch, len: 0 };
    match out.write_fmt(value) {
        Ok(()) => Reply::scratch(content_type, out.len),
        Err(_) => Reply::status(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

impl<T: fmt::Display> IntoReply for Text<T> {
    fn into_reply(self, scratch: &mut [u8]) -> Reply {
        format("text/plain; charset=utf-8", format_args!("{}", self.0), scratch)
    }
}

impl<T: fmt::Display> IntoReply for Html<T> {
    fn into_reply(self, scratch: &mut [u8]) -> Reply {
        format("text/html; charset=utf-8", format_args!("{}", self.0), scratch)
    }
}
