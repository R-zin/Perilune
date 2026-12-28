//! The smallest server: one page.
#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_net::Stack;
use esp_backtrace as _;
use perilune::{Config, Reply, Req, Server, routes};
use perilune_examples::{Buffers, WORKERS, start};
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

fn index(_: Req<'_, ()>) -> Reply {
    Reply::html("<!doctype html><title>Perilune</title><h1>Hello from the ESP32</h1>")
}

routes! {
    static ROUTES: () = {
        GET "/" => sync index,
    };
}

#[embassy_executor::task(pool_size = WORKERS)]
async fn web(stack: Stack<'static>, buffers: &'static mut Buffers) -> ! {
    Server::new(ROUTES, &(), Config::DEFAULT).serve(stack, 80, buffers).await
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
