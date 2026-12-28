# Configuration

## Crate features of `perilune`

| Feature | Default | Adds |
| --- | --- | --- |
| `embassy` | yes | `Server` on embassy-net |
| `ipv4` | yes | IPv4 for `Server` |
| `ipv6` | no | IPv6 for `Server` |
| `json` | yes | `Json<T>` |
| `query` | yes | `Query<T>` |
| `host` | no | `host`, the in-memory transport for `cargo test`; needs `std` |

## `Limits`

They cost no RAM. The request buffer must be large enough for them.

| Field | Default | Status beyond it |
| --- | --- | --- |
| `request_line` | 512 bytes | 414 |
| `headers` | 32 | 431 |
| `head_bytes` | 2,048 | 431 |
| `body_bytes` | 1,024 | 413 |

## `Timeouts`

See [deadlines](../concepts/connection.md#deadlines).

## Buffers

`Buffers<RX, TX, REQ, SCRATCH>` costs exactly the sum of its parameters for each worker. Keep `TX` at
4 × MSS or more; the MSS is 1,452 with the default MTU of `esp-radio`.

## Statuses the server sends itself

| Status | Cause |
| --- | --- |
| 400 | malformed request, or an extractor that cannot parse its value |
| 404, 405 | no route for the path, or none for the method |
| 408 | the head or body deadline passed |
| 411 | chunked request body |
| 413, 414, 431 | a limit |
| 415 | `Json` without a JSON content type |
| 417 | an `Expect` other than `100-continue` |
| 500 | a response larger than the scratch buffer |
| 501 | an unknown method or transfer coding |
| 505 | not HTTP/1.x |
