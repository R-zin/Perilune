# Life of a connection

## Workers

A worker is one task with one socket and one set of buffers. It accepts a client, serves it until
either side ends the connection, and accepts the next.

smoltcp has no accept queue. **When every worker is busy, a new client is refused with a reset**, so the
number of workers is the number of clients at once. A browser opens up to six connections to one
device. Eviction of idle clients is planned for Phase 2.

| Buffer of one worker | Default in the examples | Holds |
| --- | --- | --- |
| RX | 2,904 | TCP receive window, 2 × MSS |
| TX | 5,808 | TCP send buffer, 4 × MSS |
| Request | 3,072 | one request, head and body |
| Scratch | 1,024 | one dynamic response body |

That is 12,808 bytes per worker, and 51,232 bytes for four. The task itself adds
1,112 bytes per worker in the `hello` example on C3: the parser, the socket handle and the router
slot.

## One request

1. **Head.** Bytes go from the RX buffer to the request buffer, and the parser continues where it
   stopped. It refuses what it cannot read in exactly one way: bare line feeds, folded headers, two
   `Content-Length` headers, or a length next to `Transfer-Encoding`.
2. **Body.** The whole body is received before the handler runs.
3. **Handler.** Arguments are extracted, then the handler runs in the router slot and returns a `Reply`.
4. **Commit.** Head and body are written into the TX buffer in one step, so the network stack never
   sees half of a response. Nagle's algorithm is off, so the last segment does not wait for an ACK.
5. **Next.** Bytes of a further request that already arrived are used first. The connection stays open
   unless the client asked otherwise or the request was refused.

A response takes more than one commit when it is larger than the free TX space, or when earlier
bytes are still unacknowledged and the free space wraps around the end of the ring. `Stats::split`
counts these.

## Deadlines

Each phase has an absolute end. Sending one byte at a time does not move it.

| Phase | Default | When it passes |
| --- | --- | --- |
| Handshake | 3 s | the worker accepts again |
| Head | 5 s from accept, or from the first byte of a later request | 408, or a silent close if nothing arrived |
| Idle | 5 s | closed |
| Body | 10 s | 408 |
| Handler | none | |
| Response | 10 s | reset |
| Close | 1 s | reset |

Refusals close the connection. The server first waits for the client to close too, up to the close
deadline, because an early reset can make a client discard the answer it was sent.

## What Phase 1 does not do

It has no eviction, no limit per address, no rate limit and no minimum transfer rate. A few clients
can still hold all workers for the length of a deadline, again and again. Do not expose it to a
hostile network yet.
