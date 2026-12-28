//! Chip and Wi-Fi bring-up shared by the examples.
#![no_std]

use embassy_executor::Spawner;
use embassy_net::{Runner, Stack, StackResources};
use embassy_time::{Duration, Timer, with_timeout};
use esp_hal::clock::CpuClock;
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::sta::StationConfig;
use esp_radio::wifi::{AuthenticationMethodConfig, Config, Interface, WifiController};
use static_cell::StaticCell;

/// Clients that can be connected at once. Each worker owns one socket.
pub const WORKERS: usize = 4;

/// One worker's buffers: RX 2 × MSS, TX 4 × MSS, request, response scratch.
/// `WORKERS` of these are the largest part of the server's RAM.
pub type Buffers = perilune::Buffers<2904, 5808, 3072, 1024>;

const SSID: &str = match option_env!("WIFI_SSID") {
    Some(s) => s,
    None => "",
};
const PASSWORD: &str = match option_env!("WIFI_PASSWORD") {
    Some(s) => s,
    None => "",
};

/// Starts the chip, joins the Wi-Fi network from `WIFI_SSID` and
/// `WIFI_PASSWORD` (read at build time), and waits for an address.
pub async fn start(spawner: Spawner) -> Stack<'static> {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The radio driver allocates its buffers here. Perilune does not use a heap.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE);
    esp_alloc::heap_allocator!(size: 36 * 1024);
    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);

    if SSID.is_empty() {
        println!("Set WIFI_SSID and WIFI_PASSWORD when you build, then flash again.");
        loop {
            Timer::after_secs(60).await;
        }
    }

    // Power save is off by default, which keeps the receive latency low.
    let controller = WifiController::new(p.WIFI, Default::default()).expect("Wi-Fi starts");
    let rng = Rng::new();
    let seed = u64::from(rng.random()) << 32 | u64::from(rng.random());

    static RESOURCES: StaticCell<StackResources<{ WORKERS + 1 }>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        Interface::station(),
        embassy_net::Config::dhcpv4(Default::default()),
        RESOURCES.init(StackResources::new()),
        seed,
    );
    spawner.spawn(network(runner).unwrap());
    spawner.spawn(wifi(controller).unwrap());

    stack.wait_config_up().await;
    if let Some(config) = stack.config_v4() {
        println!("Listening on http://{}/", config.address.address());
    }
    stack
}

#[embassy_executor::task]
async fn network(mut runner: Runner<'static, Interface>) -> ! {
    runner.run().await
}

/// Keeps the station connected.
#[embassy_executor::task]
async fn wifi(mut controller: WifiController<'static>) -> ! {
    let authentication = if PASSWORD.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(PASSWORD.try_into().expect("a valid password"))
    };
    let station = StationConfig::default()
        .with_ssid(SSID.try_into().expect("a valid SSID"))
        .with_authentication(authentication);
    controller.set_config(&Config::Station(station)).expect("a valid Wi-Fi configuration");
    loop {
        match with_timeout(Duration::from_secs(15), controller.connect_async()).await {
            Ok(Ok(_)) => {
                println!("Wi-Fi connected");
                let _ = controller.wait_for_disconnect_async().await;
                println!("Wi-Fi disconnected");
            }
            Ok(Err(e)) => println!("Wi-Fi: {e:?}"),
            Err(_) => println!("Wi-Fi: no answer from {SSID}"),
        }
        Timer::after_secs(2).await;
    }
}
