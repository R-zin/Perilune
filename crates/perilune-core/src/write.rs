//! Response serialization.
//!
//! A response is treated as one logical byte string. [`Response::fill`] copies
//! any window of it into a buffer, so the usual case is a single call that puts
//! head and body into the TX ring together. When the ring has wrapped, or the
//! response is larger than the ring, the same function resumes at an offset.

use crate::reply::{Reply, StatusCode};
use crate::request::Method;

pub(crate) struct Response<'a> {
    pub(crate) status: StatusCode,
    pub(crate) content_type: &'static str,
    pub(crate) headers: &'static [(&'static str, &'static str)],
    pub(crate) allow: u8,
    pub(crate) connection: Option<&'static str>,
    pub(crate) body: &'a [u8],
    /// Send the head only, as for `HEAD`.
    pub(crate) head_only: bool,
}

struct Window<'b> {
    skip: usize,
    buf: &'b mut [u8],
    used: usize,
    total: usize,
}

impl Window<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.total += bytes.len();
        let start = self.skip.min(bytes.len());
        self.skip -= start;
        let rest = &bytes[start..];
        let n = rest.len().min(self.buf.len() - self.used);
        self.buf[self.used..self.used + n].copy_from_slice(&rest[..n]);
        self.used += n;
    }

    fn put_number(&mut self, mut n: usize) {
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.put(&digits[at..]);
    }

    fn put_header(&mut self, name: &str, value: &str) {
        self.put(name.as_bytes());
        self.put(b": ");
        self.put(value.as_bytes());
        self.put(b"\r\n");
    }
}

impl<'a> Response<'a> {
    pub(crate) fn new(
        reply: &Reply,
        body: &'a [u8],
        method: Method,
        connection: Option<&'static str>,
    ) -> Self {
        Self {
            status: reply.status,
            content_type: reply.content_type,
            headers: reply.headers,
            allow: reply.allow,
            connection,
            body,
            head_only: method == Method::Head,
        }
    }

    /// Copies the response from byte `offset` on into `buf`. Returns how many
    /// bytes were copied and how long the whole response is.
    pub(crate) fn fill(&self, offset: usize, buf: &mut [u8]) -> (usize, usize) {
        let mut w = Window { skip: offset, buf, used: 0, total: 0 };
        w.put(b"HTTP/1.1 ");
        w.put_number(self.status.0 as usize);
        w.put(b" ");
        w.put(self.status.reason().as_bytes());
        w.put(b"\r\n");
        let has_body = self.status.allows_body();
        if has_body {
            if !self.content_type.is_empty() {
                w.put_header("Content-Type", self.content_type);
            }
            w.put(b"Content-Length: ");
            w.put_number(self.body.len());
            w.put(b"\r\n");
        }
        for (name, value) in self.headers {
            w.put_header(name, value);
        }
        if self.allow != 0 {
            w.put(b"Allow: ");
            let mut first = true;
            for m in Method::ALL {
                if self.allow & m.bit() != 0 {
                    if !first {
                        w.put(b", ");
                    }
                    w.put(m.as_str().as_bytes());
                    first = false;
                }
            }
            w.put(b"\r\n");
        }
        if let Some(value) = self.connection {
            w.put_header("Connection", value);
        }
        w.put(b"\r\n");
        if has_body && !self.head_only {
            w.put(self.body);
        }
        (w.used, w.total)
    }

    pub(crate) fn len(&self) -> usize {
        self.fill(0, &mut []).1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(head_only: bool) -> Response<'static> {
        Response {
            status: StatusCode::METHOD_NOT_ALLOWED,
            content_type: "text/plain",
            headers: &[("Cache-Control", "no-store")],
            allow: Method::Get.bit() | Method::Post.bit(),
            connection: Some("close"),
            body: b"no",
            head_only,
        }
    }

    const WIRE: &str = "HTTP/1.1 405 Method Not Allowed\r\nContent-Type: text/plain\r\n\
        Content-Length: 2\r\nCache-Control: no-store\r\nAllow: GET, POST\r\n\
        Connection: close\r\n\r\nno";

    #[test]
    fn every_window_of_every_size_is_a_slice_of_the_response() {
        let r = sample(false);
        assert_eq!(r.len(), WIRE.len());
        for offset in 0..=WIRE.len() {
            for size in 0..=WIRE.len() - offset {
                let mut buf = vec![0; size];
                assert_eq!(r.fill(offset, &mut buf), (size, WIRE.len()));
                assert_eq!(buf, &WIRE.as_bytes()[offset..offset + size]);
            }
        }
    }

    #[test]
    fn head_reports_the_length_without_the_body() {
        let r = sample(true);
        let mut buf = [0; 512];
        let (n, total) = r.fill(0, &mut buf);
        assert_eq!(n, total);
        assert_eq!(&buf[..n], &WIRE.as_bytes()[..WIRE.len() - 2]);
    }

    #[test]
    fn statuses_without_a_body_send_neither_body_nor_length() {
        for status in [StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED] {
            let r = Response { status, allow: 0, headers: &[], ..sample(false) };
            let mut buf = [0; 512];
            let (n, _) = r.fill(0, &mut buf);
            let text = core::str::from_utf8(&buf[..n]).unwrap();
            assert!(!text.contains("Content-"), "{text}");
            assert!(text.ends_with("\r\n\r\n"));
        }
    }
}
