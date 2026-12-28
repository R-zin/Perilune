//! Storage for one handler future of any type, without a heap.
//!
//! This is the only module of the crate with `unsafe` code. Everything in it is
//! private to the crate for a reason: a [`SlotFuture`] that is forgotten with
//! `mem::forget` leaves its future in the slot, and reusing the slot would then
//! overwrite a pinned value without dropping it. Only `dispatch` creates one,
//! and it awaits it on the spot.
#![allow(unsafe_code)]

use core::{
    future::Future,
    marker::PhantomData,
    mem::{MaybeUninit, align_of, size_of},
    pin::Pin,
    ptr::NonNull,
    task::{Context, Poll},
};

use super::Handler;
use crate::reply::Reply;
use crate::request::Req;

const ALIGN: usize = 8;

#[repr(C, align(8))]
pub(crate) struct Slot<const N: usize>([MaybeUninit<u8>; N]);

/// An owned handler future that lives in a [`Slot`].
pub(crate) struct SlotFuture<'a>(
    NonNull<dyn Future<Output = Reply> + 'a>,
    PhantomData<&'a mut [MaybeUninit<u8>]>,
);

impl<const N: usize> Slot<N> {
    pub(crate) const fn new() -> Self {
        Self([MaybeUninit::uninit(); N])
    }

    fn place<'a, F: Future<Output = Reply> + 'a>(&'a mut self, future: F) -> SlotFuture<'a> {
        const {
            assert!(
                size_of::<F>() <= N,
                "handler future is larger than the router slot; raise `slot` in `routes!`"
            );
            assert!(align_of::<F>() <= ALIGN, "handler future needs more than 8-byte alignment");
        }
        let p = self.0.as_mut_ptr().cast::<F>();
        // SAFETY: `p` is valid for writes of `F`: the size and alignment were
        // checked above and the slot is borrowed exclusively for 'a.
        unsafe { p.write(future) };
        let erased: *mut (dyn Future<Output = Reply> + 'a) = p;
        // SAFETY: `p` comes from a reference, so it is not null.
        SlotFuture(unsafe { NonNull::new_unchecked(erased) }, PhantomData)
    }
}

impl Future for SlotFuture<'_> {
    type Output = Reply;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Reply> {
        // SAFETY: the pointer was made from an initialized future that this
        // handle owns, and the slot stays borrowed while the handle exists.
        let future = unsafe { self.0.as_mut() };
        // SAFETY: the future is never moved out of the slot, and it is dropped
        // before the slot is reused: `Drop` below runs because crate code never
        // forgets a `SlotFuture`.
        unsafe { Pin::new_unchecked(future) }.poll(cx)
    }
}

impl Drop for SlotFuture<'_> {
    fn drop(&mut self) {
        // SAFETY: the handle owns an initialized future, and this is the only
        // place that drops it.
        unsafe { self.0.as_ptr().drop_in_place() }
    }
}

/// The type-erased entry point of handler `H`. One copy is made per handler;
/// the route table stores its address.
pub(super) fn erased<'a, S, H, M, const N: usize>(
    req: Req<'a, S>,
    slot: &'a mut Slot<N>,
) -> SlotFuture<'a>
where
    S: 'static,
    H: Handler<S, M>,
{
    const { assert!(size_of::<H>() == 0, "handlers must be functions or capture-free closures") };
    // SAFETY: `H` is zero-sized, so a dangling aligned pointer is valid for
    // reading it. `route` was given a value of `H`, and `H` is `Copy`, so
    // making another one is allowed.
    let handler = unsafe { NonNull::<H>::dangling().read() };
    slot.place(handler.call(req))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StatusCode;
    use core::cell::Cell;
    use core::task::Waker;
    use std::rc::Rc;

    struct OnDrop(Rc<Cell<u32>>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    fn poll_once<F: Future>(f: Pin<&mut F>) -> Poll<F::Output> {
        f.poll(&mut Context::from_waker(Waker::noop()))
    }

    async fn yield_now() {
        let mut done = false;
        core::future::poll_fn(|_| {
            if core::mem::replace(&mut done, true) { Poll::Ready(()) } else { Poll::Pending }
        })
        .await
    }

    #[test]
    fn a_self_referential_future_runs_in_place_and_is_dropped_once() {
        let drops = Rc::new(Cell::new(0));
        let mut slot = Slot::<256>::new();
        for round in 1..=3 {
            let guard = OnDrop(drops.clone());
            let mut f = core::pin::pin!(slot.place(async move {
                let data = [round; 4];
                let borrowed = &data; // held across the await
                yield_now().await;
                let _guard = guard;
                Reply::status(StatusCode(borrowed.iter().sum()))
            }));
            assert!(poll_once(f.as_mut()).is_pending());
            assert_eq!(poll_once(f.as_mut()), Poll::Ready(Reply::status(StatusCode(4 * round))));
        }
        assert_eq!(drops.get(), 3);
    }

    #[test]
    fn dropping_a_pending_future_drops_its_state() {
        let drops = Rc::new(Cell::new(0));
        let mut slot = Slot::<256>::new();
        {
            let guard = OnDrop(drops.clone());
            let mut f = core::pin::pin!(slot.place(async move {
                let _guard = guard;
                yield_now().await;
                Reply::status(StatusCode::OK)
            }));
            assert!(poll_once(f.as_mut()).is_pending());
            assert_eq!(drops.get(), 0);
        }
        assert_eq!(drops.get(), 1);
    }
}
