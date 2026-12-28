//! Routes are plain data: a method, a pattern and a function pointer. The table
//! sits in `.rodata`, and one copy of `dispatch` serves every route.

mod slot;

use core::future::Future;

use crate::extract::FromReq;
use crate::reply::{IntoReply, Reply, StatusCode};
use crate::request::{Method, Req};
pub(crate) use slot::Slot;
use slot::{SlotFuture, erased};

/// Most `{captures}` in one pattern.
pub const MAX_CAPTURES: usize = 4;

/// Default size of the buffer for a running handler's future, in bytes.
pub const DEFAULT_SLOT: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Params<'a> {
    values: [&'a str; MAX_CAPTURES],
    len: u8,
    next: u8,
}

impl<'a> Params<'a> {
    pub(crate) const EMPTY: Self = Self { values: [""; MAX_CAPTURES], len: 0, next: 0 };

    pub(crate) fn get(&self, index: usize) -> Option<&'a str> {
        self.values[..self.len as usize].get(index).copied()
    }

    pub(crate) fn take(&mut self) -> Option<&'a str> {
        let value = self.get(self.next as usize)?;
        self.next += 1;
        Some(value)
    }

    fn push(&mut self, value: &'a str) -> bool {
        match self.values.get_mut(self.len as usize) {
            Some(v) => {
                *v = value;
                self.len += 1;
                true
            }
            None => false,
        }
    }
}

/// An `async fn` that can serve a route.
///
/// Implemented for functions of up to six [extractors](FromReq), and for
/// functions that take the whole [`Req`] and return a [`Reply`]. `M` only
/// tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot serve a route",
    note = "a handler is an `async fn` whose arguments implement `FromReq` (such as `State`, \
            `Path`, `Query`, `Json`) and whose result implements `IntoReply`",
    note = "write `sync` before the name of a handler that is not async"
)]
pub trait Handler<S: 'static, M>: Copy + 'static {
    /// How many captures the arguments take.
    const CAPTURES: usize;

    /// Runs the handler.
    fn call<'a>(self, req: Req<'a, S>) -> impl Future<Output = Reply> + 'a;
}

/// Marks handlers that take the whole request.
pub struct ByReq;

impl<S, F> Handler<S, ByReq> for F
where
    S: 'static,
    // `Reply` only: the scratch buffer went to the handler with the request, so
    // nothing is left here to serialize another type into.
    F: for<'b> AsyncFn(Req<'b, S>) -> Reply + Copy + 'static,
{
    const CAPTURES: usize = 0;

    async fn call<'a>(self, req: Req<'a, S>) -> Reply {
        self(req).await
    }
}

macro_rules! handler {
    ($($arg:ident)*) => {
        #[allow(non_snake_case, unused_mut, unused_variables, clippy::redundant_closure_call)]
        impl<S, F, R, $($arg,)*> Handler<S, ($($arg,)*)> for F
        where
            S: 'static,
            F: AsyncFn($($arg),*) -> R + Copy + 'static,
            R: IntoReply,
            $($arg: FromReq<S> + 'static,)*
        {
            const CAPTURES: usize = 0 $(+ $arg::CAPTURES)*;

            fn call<'a>(self, mut req: Req<'a, S>) -> impl Future<Output = Reply> + 'a {
                // Extract now, so the future holds the values but not `req`.
                let args = (|| Ok::<_, Reply>(($($arg::from_req(&mut req)?,)*)))();
                let scratch = req.scratch;
                async move {
                    match args {
                        Ok(($($arg,)*)) => self($($arg),*).await.into_reply(scratch),
                        Err(reply) => reply,
                    }
                }
            }
        }
    };
}
handler!();
handler!(A);
handler!(A B);
handler!(A B C);
handler!(A B C D);
handler!(A B C D E);
handler!(A B C D E G);

type SyncFn<S> = for<'a> fn(Req<'a, S>) -> Reply;
type AsyncFnPtr<S, const N: usize> = for<'a> fn(Req<'a, S>, &'a mut Slot<N>) -> SlotFuture<'a>;

enum Run<S: 'static, const N: usize> {
    Sync(SyncFn<S>),
    Async(AsyncFnPtr<S, N>),
}

/// One entry of a route table. Usually made by [`routes!`](crate::routes).
///
/// `N` is the size of the buffer that holds a running handler's future.
pub struct Route<S: 'static, const N: usize = DEFAULT_SLOT> {
    method: Method,
    path: &'static str,
    run: Run<S, N>,
}

/// A route to an `async` handler.
///
/// In a `static` or `const`, a malformed pattern, or a handler that takes more
/// captures than the pattern has, is a compile error.
pub const fn route<S: 'static, H: Handler<S, M>, M, const N: usize>(
    method: Method,
    path: &'static str,
    _handler: H,
) -> Route<S, N> {
    assert!(
        captures(path) >= H::CAPTURES,
        "the handler has more `Path` arguments than the pattern has captures"
    );
    Route { method, path, run: Run::Async(erased::<S, H, M, N>) }
}

/// A route to a plain function, which needs no future slot.
pub const fn route_sync<S: 'static, const N: usize>(
    method: Method,
    path: &'static str,
    handler: SyncFn<S>,
) -> Route<S, N> {
    captures(path);
    Route { method, path, run: Run::Sync(handler) }
}

/// Counts the captures of a pattern and panics when it is malformed.
const fn captures(path: &str) -> usize {
    let p = path.as_bytes();
    assert!(!p.is_empty() && p[0] == b'/', "a route pattern starts with `/`");
    let (mut i, mut n) = (0, 0);
    while i < p.len() {
        match p[i] {
            b'{' => {
                assert!(p[i - 1] == b'/', "a capture fills a whole path segment");
                while i < p.len() && p[i] != b'}' {
                    assert!(p[i] != b'/', "unclosed `{{` in a route pattern");
                    i += 1;
                }
                assert!(i < p.len(), "unclosed `{{` in a route pattern");
                assert!(
                    i + 1 == p.len() || p[i + 1] == b'/',
                    "a capture fills a whole path segment"
                );
                n += 1;
            }
            b'}' => panic!("`}}` without `{{` in a route pattern"),
            b'?' | b'#' => panic!("a route pattern has no query or fragment"),
            _ => {}
        }
        i += 1;
    }
    assert!(n <= MAX_CAPTURES, "too many captures in a route pattern");
    n
}

/// Whether every path that `b` matches is also matched by `a`.
const fn covers(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b'{' {
            // The segment of `b` must not be empty, like that of a request.
            if b[j] == b'/' {
                return false;
            }
            while i < a.len() && a[i] != b'/' {
                i += 1;
            }
            while j < b.len() && b[j] != b'/' {
                j += 1;
            }
        } else {
            if a[i] != b[j] {
                return false;
            }
            i += 1;
            j += 1;
        }
    }
    i == a.len() && j == b.len()
}

/// Panics when a route can never run because an earlier one with the same
/// method matches all of its paths. [`routes!`](crate::routes) calls this at
/// compile time.
pub const fn check_routes<S: 'static, const N: usize>(routes: &[Route<S, N>]) {
    let mut j = 1;
    while j < routes.len() {
        let mut i = 0;
        while i < j {
            assert!(
                routes[i].method as u8 != routes[j].method as u8
                    || !covers(routes[i].path, routes[j].path),
                "unreachable route: an earlier route with the same method already matches its paths"
            );
            i += 1;
        }
        j += 1;
    }
}

/// Matches a raw path. Static segments are compared as sent; captures are
/// decoded later, by the extractor.
fn matches<'p>(pattern: &str, path: &'p str, params: &mut Params<'p>) -> bool {
    *params = Params::EMPTY;
    let (mut pattern, mut path) = (pattern, path);
    loop {
        let Some((literal, rest)) = pattern.split_once('{') else { return pattern == path };
        let Some(tail) = path.strip_prefix(literal) else { return false };
        let end = tail.find('/').unwrap_or(tail.len());
        if end == 0 || !params.push(&tail[..end]) {
            return false;
        }
        path = &tail[end..];
        pattern = rest.split_once('}').map_or("", |(_, r)| r);
    }
}

/// Finds and runs the handler. The first matching route wins. There is one copy
/// per state type and slot size, however many routes exist.
pub(crate) async fn dispatch<S: 'static, const N: usize>(
    routes: &'static [Route<S, N>],
    mut req: Req<'_, S>,
    slot: &mut Slot<N>,
) -> Reply {
    let wanted = if req.method == Method::Head { Method::Get } else { req.method };
    let mut allow = 0;
    for r in routes {
        if !matches(r.path, req.path, &mut req.params) {
            continue;
        }
        if r.method != wanted && r.method != req.method {
            allow |= r.method.bit();
            continue;
        }
        return match r.run {
            Run::Sync(f) => f(req),
            Run::Async(f) => f(req, slot).await,
        };
    }
    if allow == 0 {
        return Reply::status(StatusCode::NOT_FOUND);
    }
    if allow & Method::Get.bit() != 0 {
        allow |= Method::Head.bit();
    }
    Reply::status(StatusCode::METHOD_NOT_ALLOWED).with_allow(allow)
}

/// Declares a route table.
///
/// ```
/// use perilune_core::{routes, Json, Path, Reply, Req, State, StatusCode};
///
/// struct App { leds: u8 }
///
/// fn index(_: Req<'_, App>) -> Reply { Reply::html("<h1>Hello</h1>") }
/// async fn led(State(app): State<App>, Path(n): Path<u8>) -> StatusCode {
///     if n < app.leds { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
/// }
///
/// routes! {
///     static ROUTES: App = {
///         GET "/" => sync index,
///         POST "/led/{n}" => led,
///     };
/// }
/// ```
///
/// Mistakes in the table are compile errors: a malformed pattern, a route that
/// an earlier one hides, or a handler with more `Path` arguments than captures.
///
/// ```compile_fail
/// use perilune_core::{routes, Path};
/// async fn led(Path(_n): Path<u8>) {}
/// routes! { static ROUTES: () = { GET "/led" => led, }; }
/// ```
///
/// ```compile_fail
/// use perilune_core::routes;
/// async fn ok() {}
/// routes! { static ROUTES: () = { GET "/{any}" => ok, GET "/led" => ok, }; }
/// ```
///
/// So is a handler whose future does not fit the slot:
///
/// ```compile_fail
/// use perilune_core::{host, routes};
/// async fn big() { let x = [0u8; 300]; core::future::ready(()).await; drop(x); }
/// routes! { static ROUTES: () = { GET "/" => big, }; }
/// host::serve(ROUTES, &(), b"");
/// ```
///
/// `static ROUTES: App [512] = { … }` gives handler futures 512 bytes instead
/// of [`DEFAULT_SLOT`]. Every connection pays for the slot.
///
/// A table of more than about 120 routes needs a higher `recursion_limit`.
#[macro_export]
macro_rules! routes {
    ($(#[$meta:meta])* $vis:vis static $name:ident: $state:ty = { $($body:tt)* };) => {
        $crate::routes! {
            $(#[$meta])* $vis static $name: $state [$crate::DEFAULT_SLOT] = { $($body)* };
        }
    };
    ($(#[$meta:meta])* $vis:vis static $name:ident: $state:ty [$slot:expr] = { $($body:tt)* };) => {
        $(#[$meta])*
        $vis static $name: &[$crate::Route<$state, { $slot }>] = {
            const TABLE: &[$crate::Route<$state, { $slot }>] =
                $crate::__routes!([] $($body)*);
            $crate::check_routes(TABLE);
            TABLE
        };
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __routes {
    ([$($done:expr,)*]) => { &[$($done,)*] };
    ([$($done:expr,)*] $method:ident $path:literal => sync $handler:path $(, $($rest:tt)*)?) => {
        $crate::__routes!(
            [$($done,)* $crate::route_sync($crate::__method!($method), $path, $handler),]
            $($($rest)*)?
        )
    };
    ([$($done:expr,)*] $method:ident $path:literal => $handler:path $(, $($rest:tt)*)?) => {
        $crate::__routes!(
            [$($done,)* $crate::route($crate::__method!($method), $path, $handler),]
            $($($rest)*)?
        )
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __method {
    (GET) => {
        $crate::Method::Get
    };
    (HEAD) => {
        $crate::Method::Head
    };
    (POST) => {
        $crate::Method::Post
    };
    (PUT) => {
        $crate::Method::Put
    };
    (DELETE) => {
        $crate::Method::Delete
    };
    (PATCH) => {
        $crate::Method::Patch
    };
    (OPTIONS) => {
        $crate::Method::Options
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pattern: &str, path: &str) -> Option<Vec<String>> {
        let mut p = Params::EMPTY;
        matches(pattern, path, &mut p)
            .then(|| (0..).map_while(|i| p.get(i).map(Into::into)).collect())
    }

    #[test]
    fn patterns_match_whole_segments() {
        assert_eq!(params("/", "/"), Some(vec![]));
        assert_eq!(params("/a/b", "/a/b"), Some(vec![]));
        assert_eq!(params("/a/b", "/a/b/"), None);
        assert_eq!(params("/led/{n}", "/led/7"), Some(vec!["7".into()]));
        assert_eq!(params("/led/{n}", "/led/"), None);
        assert_eq!(params("/led/{n}", "/led/7/x"), None);
        assert_eq!(
            params("/{a}/x/{b}/{c}/{d}", "/1/x/2/3/4"),
            Some(vec!["1".into(), "2".into(), "3".into(), "4".into()])
        );
        assert_eq!(params("/{a}/x", "/1/y"), None);
        assert_eq!(params("/{a}", "/a%2Fb"), Some(vec!["a%2Fb".into()]));
    }

    #[test]
    fn covering_patterns() {
        assert!(covers("/a", "/a"));
        assert!(covers("/{x}", "/a"));
        assert!(covers("/{x}/b", "/{y}/b"));
        assert!(!covers("/a", "/{x}"));
        assert!(!covers("/{x}", "/a/b"));
        assert!(!covers("/{x}", "/"));
        assert!(!covers("/a/{x}", "/a/"));
    }

    #[test]
    fn malformed_patterns_panic() {
        for bad in
            ["", "a", "/{x", "/a{x}", "/{x}b", "/x}", "/{a/b}", "/a?b", "/{a}/{b}/{c}/{d}/{e}"]
        {
            assert!(std::panic::catch_unwind(|| captures(bad)).is_err(), "{bad}");
        }
        assert_eq!(captures("/{a}/b/{c}"), 2);
    }
}
