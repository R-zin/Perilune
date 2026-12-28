//! A small JSON API with shared state.
#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use embassy_executor::Spawner;
use embassy_net::Stack;
use embassy_time::Instant;
use esp_backtrace as _;
use perilune::{Config, Json, Path, Query, Server, State, StatusCode, routes};
use perilune_examples::{Buffers, WORKERS, start};
use serde::{Deserialize, Serialize};
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// State shared by all connections. Use atomics or an `embassy_sync` mutex for
/// anything that changes.
struct App {
    levels: [AtomicU32; 4],
}

static APP: App = App { levels: [const { AtomicU32::new(0) }; 4] };

#[derive(Serialize)]
struct Status {
    uptime_ms: u64,
    levels: [u32; 4],
}

#[derive(Serialize, Deserialize)]
struct Level {
    level: u32,
}

#[derive(Deserialize)]
struct Greeting {
    name: Option<heapless::String<32>>,
}

#[derive(Serialize)]
struct Greeted {
    hello: heapless::String<32>,
}

async fn status(State(app): State<App>) -> Json<Status> {
    Json(Status {
        uptime_ms: Instant::now().as_millis(),
        levels: [0, 1, 2, 3].map(|i: usize| app.levels[i].load(Relaxed)),
    })
}

async fn level(State(app): State<App>, Path(id): Path<usize>) -> Result<Json<Level>, StatusCode> {
    let level = app.levels.get(id).ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(Level { level: level.load(Relaxed) }))
}

async fn set_level(
    State(app): State<App>,
    Path(id): Path<usize>,
    Json(new): Json<Level>,
) -> StatusCode {
    match app.levels.get(id) {
        Some(_) if new.level > 100 => StatusCode::UNPROCESSABLE_CONTENT,
        Some(level) => {
            level.store(new.level, Relaxed);
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}

async fn hello(Query(q): Query<Greeting>) -> Json<Greeted> {
    let hello = q.name.unwrap_or_else(|| heapless::String::try_from("moon").unwrap_or_default());
    Json(Greeted { hello })
}

routes! {
    static ROUTES: App = {
        GET "/api/status" => status,
        GET "/api/levels/{id}" => level,
        PUT "/api/levels/{id}" => set_level,
        GET "/api/hello" => hello,
    };
}

#[embassy_executor::task(pool_size = WORKERS)]
async fn web(stack: Stack<'static>, buffers: &'static mut Buffers) -> ! {
    Server::new(ROUTES, &APP, Config::DEFAULT).serve(stack, 80, buffers).await
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    let stack = start(spawner).await;
    static BUFFERS: [ConstStaticCell<Buffers>; WORKERS] =
        [const { ConstStaticCell::new(Buffers::new()) }; WORKERS];
    for buffers in &BUFFERS {
        spawner.spawn(web(stack, buffers.take()).unwrap());
    }
    core::future::pending().await
}
