# Perilune

**HTTP, close to the metal.** A `no_std`, no-alloc HTTP/1.1 server for ESP32, C3, C6 and S3 on
[Embassy](https://embassy.dev).

> **Status: Phase 1 of 4, not released.** The code passes its tests on a computer and builds for all
> four chips. It has not been measured on hardware, and it is not ready for a hostile network.

```rust,ignore
fn index(_: Req<'_, App>) -> Reply {
    Reply::html("<h1>Perilune</h1>")
}

async fn set_level(State(app): State<App>, Path(id): Path<usize>, Json(new): Json<Level>) -> StatusCode {
    match app.levels.get(id) {
        Some(level) => { level.store(new.level, Relaxed); StatusCode::NO_CONTENT }
        None => StatusCode::NOT_FOUND,
    }
}

routes! {
    static ROUTES: App = {
        GET "/" => sync index,
        PUT "/api/levels/{id}" => set_level,
    };
}
```

- **One response, one commit.** Head and body enter the TX buffer together, so a small response is one
  TCP segment.
- **Routes are data.** A table of function pointers in flash, checked at compile time.
- **Absolute deadlines.** A client that trickles bytes does not hold a worker beyond them.
- **Testable without a board.** The same table runs in `cargo test`.

## Documentation

- [Start](docs/start.md): tools, first server, flashing, troubleshooting
- Guides: [routing](docs/guides/routing.md), [JSON](docs/guides/json.md)
- Concepts: [life of a connection](docs/concepts/connection.md)
- Reference: [configuration](docs/reference/configuration.md)
- [Research](docs/research.md) behind the design

## Layout

| Path | Contents |
| --- | --- |
| `crates/perilune` | the crate you depend on; re-exports the others |
| `crates/perilune-core` | parser, router and response writer, without I/O |
| `crates/perilune-embassy` | transport and server on embassy-net |
| `examples` | firmware for the four chips |
| `benches/size` | flash per route, with budgets that CI enforces |
| `fuzz` | fuzz targets for the parser and for whole connections |

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
