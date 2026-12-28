# Start

You need an ESP32, C3, C6 or S3 board with USB, a 2.4 GHz Wi-Fi network, and about 15 minutes.

## 1. Install the tools

Install Rust with [rustup](https://rustup.rs), then the flashing tool:

```bash
cargo install espflash --version 4.7.0 --locked
```

**C3 and C6 (RISC-V)** need nothing else. `rust-toolchain.toml` pins the compiler and its targets, and
rustup downloads them on the first build.

**ESP32 and S3 (Xtensa)** need Espressif's compiler fork:

```bash
cargo install espup --version 0.19.0 --locked
```

```bash
espup install --toolchain-version 1.100.0.0 --targets esp32,esp32s3
```

On Linux and macOS, load its paths in every new terminal:

```bash
. ~/export-esp.sh
```

## 2. Flash the first server

```bash
git clone https://github.com/R-zin/Perilune
```

```bash
cd Perilune/examples
```

Connect the board. The Wi-Fi name and password are compiled into the firmware:

```bash
export WIFI_SSID='your network' WIFI_PASSWORD='your password'
```

Then run the line for your chip. It builds, flashes and shows the log.

| Chip | Command |
| --- | --- |
| C3 | `cargo c3 --bin hello` |
| C6 | `cargo c6 --bin hello` |
| S3 | `cargo +esp s3 --bin hello` |
| ESP32 | `cargo +esp esp32 --bin hello` |

The log ends with the address of the board:

```text
Wi-Fi connected
Listening on http://192.168.1.50/
```

## 3. Check it

Ask twice in one command, so that curl can show the connection being kept open:

```bash
curl -v http://192.168.1.50/ http://192.168.1.50/
```

The second request should print `Re-using existing connection`, and both should answer:

```text
HTTP/1.1 200 OK
Content-Type: text/html; charset=utf-8
Content-Length: 67
```

## Size

`hello`, built with a Wi-Fi name set, in bytes. Most of the flash is the Wi-Fi driver, and the RAM
includes 51,232 for four workers and 36,864 for part of the driver's heap.

| Chip | Flash | Static RAM |
| --- | --- | --- |
| C3 | 491,890 | 183,968 |
| C6 | 580,222 | 188,484 |
| S3 | 488,197 | 186,520 |
| ESP32 | 517,733 | 221,224 |

Reproduce it with `python3 benches/size/run.py --firmware <ELF file>`.

Next: [routing](guides/routing.md), then [JSON](guides/json.md).

## Troubleshooting

| What you see | Why, and what to do |
| --- | --- |
| `Set WIFI_SSID and WIFI_PASSWORD when you build` | The variables were not set in this terminal. Export them and run again. |
| `Wi-Fi: no answer from …` again and again | Check the name. These chips do not see 5 GHz networks. |
| `Wi-Fi: …` with an authentication error | Check the password. The examples use WPA2 Personal; a network that is WPA3 only refuses them. |
| `Wi-Fi connected`, but no address | The network has no DHCP server, or it filters unknown devices. |
| The address does not answer | Your computer is on another network, or the access point isolates its clients. |
| `espflash` finds no port | Use a USB cable that carries data. On Linux, add yourself to the `dialout` group and log in again. |
| `can't find crate for core` | You are building for Xtensa without `+esp`. |
| `linker xtensa-esp32s3-elf-gcc not found` | Run `. ~/export-esp.sh` in this terminal. |
| Requests are refused while a browser is open | A browser opens up to six connections and the examples have four workers. See [connections](concepts/connection.md). |
