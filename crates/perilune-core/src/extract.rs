use core::str::FromStr;

use crate::reply::{Reply, StatusCode};
use crate::request::Req;

/// Builds one handler argument from a request.
///
/// Extractors return owned values, so a handler future does not hold the whole
/// request across an `.await`. They run in argument order.
pub trait FromReq<S: 'static>: Sized {
    /// How many `{captures}` this extractor takes. A route whose handler needs
    /// more captures than its pattern has does not compile.
    const CAPTURES: usize = 0;

    /// Extracts the value, or returns the reply to send instead.
    fn from_req(req: &mut Req<'_, S>) -> Result<Self, Reply>;
}

const BAD_REQUEST: Reply = Reply::status(StatusCode::BAD_REQUEST);

/// The application state.
pub struct State<S: 'static>(pub &'static S);

impl<S: 'static> FromReq<S> for State<S> {
    fn from_req(req: &mut Req<'_, S>) -> Result<Self, Reply> {
        Ok(Self(req.state))
    }
}

/// The next `{capture}` of the route, percent-decoded and parsed with
/// [`FromStr`]. Use one `Path` argument per capture, in pattern order.
///
/// A value that does not parse gets 400.
pub struct Path<T>(pub T);

impl<S: 'static, T: FromStr> FromReq<S> for Path<T> {
    const CAPTURES: usize = 1;

    fn from_req(req: &mut Req<'_, S>) -> Result<Self, Reply> {
        let raw = req.params.take().ok_or(BAD_REQUEST)?;
        let text = percent_decode(raw, false, req.scratch).ok_or(BAD_REQUEST)?;
        text.parse().map(Self).map_err(|_| BAD_REQUEST)
    }
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Decodes `%XX`, and `+` as a space in forms. Returns `raw` itself when there
/// is nothing to decode. `None` for a bad escape, a result that is not UTF-8,
/// or a buffer that is too small.
pub(crate) fn percent_decode<'a>(raw: &'a str, form: bool, buf: &'a mut [u8]) -> Option<&'a str> {
    if !raw.bytes().any(|b| b == b'%' || (form && b == b'+')) {
        return Some(raw);
    }
    let mut bytes = raw.bytes();
    let mut len = 0;
    while let Some(b) = bytes.next() {
        *buf.get_mut(len)? = match b {
            b'%' => hex(bytes.next()?)? << 4 | hex(bytes.next()?)?,
            b'+' if form => b' ',
            _ => b,
        };
        len += 1;
    }
    core::str::from_utf8(&buf[..len]).ok()
}

/// The query string, read into a flat struct with serde. Unknown keys are
/// ignored. A missing or malformed field gets 400; use `Option` or
/// `#[serde(default)]` for optional ones.
#[cfg(feature = "query")]
pub struct Query<T>(pub T);

#[cfg(feature = "query")]
impl<S: 'static, T: serde::de::DeserializeOwned> FromReq<S> for Query<T> {
    fn from_req(req: &mut Req<'_, S>) -> Result<Self, Reply> {
        crate::query::from_str(req.query.unwrap_or(""), req.scratch)
            .map(Self)
            .map_err(|_| BAD_REQUEST)
    }
}

/// A JSON body, in a request or a reply.
///
/// As an extractor it needs `Content-Type: application/json`, else 415, and
/// answers 400 when the body does not match `T`. As a reply it serializes into
/// the scratch buffer and becomes a 500 when the buffer is too small.
#[cfg(feature = "json")]
pub struct Json<T>(pub T);

#[cfg(feature = "json")]
impl<S: 'static, T: serde::de::DeserializeOwned> FromReq<S> for Json<T> {
    fn from_req(req: &mut Req<'_, S>) -> Result<Self, Reply> {
        let kind = req.header("content-type").unwrap_or("");
        let kind = kind.split(';').next().unwrap_or("").trim();
        if !kind.eq_ignore_ascii_case("application/json") {
            return Err(Reply::status(StatusCode::UNSUPPORTED_MEDIA_TYPE));
        }
        match serde_json_core::from_slice_escaped(req.body, req.scratch) {
            Ok((value, _)) => Ok(Self(value)),
            Err(_) => Err(BAD_REQUEST),
        }
    }
}

#[cfg(feature = "json")]
impl<T: serde::Serialize> crate::IntoReply for Json<T> {
    fn into_reply(self, scratch: &mut [u8]) -> Reply {
        match serde_json_core::to_slice(&self.0, scratch) {
            Ok(len) => Reply::scratch("application/json", len),
            Err(_) => Reply::status(StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn percent_decoding() {
        let mut buf = [0; 8];
        for (raw, form, want) in [
            ("abc", false, Some("abc")),
            ("a%20b", false, Some("a b")),
            ("a+b", false, Some("a+b")),
            ("a+b", true, Some("a b")),
            ("%C3%a9", false, Some("é")),
            ("%2F", false, Some("/")),
            ("%", false, None),
            ("%4", false, None),
            ("%zz", false, None),
            ("%+1", false, None),
            ("%ff", false, None),
            ("%41BCDEFGHI", false, None),
        ] {
            assert_eq!(percent_decode(raw, form, &mut buf), want, "{raw}");
        }
    }
}
