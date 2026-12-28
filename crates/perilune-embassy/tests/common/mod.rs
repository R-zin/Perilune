//! Two embassy-net stacks on one simulated wire that records every segment.
#![allow(unreachable_pub, missing_docs)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::task::{Context, Waker};

use embassy_futures::select::{Either3, select, select3};
use embassy_net::{Config, Ipv4Address, Ipv4Cidr, Stack, StackResources, StaticConfigV4};
use embassy_net_driver::{Capabilities, Driver, HardwareAddress, LinkState, RxToken, TxToken};
use embassy_time::{Duration, with_timeout};
use perilune_core::host::block_on;

pub const SERVER: Ipv4Address = Ipv4Address::new(10, 0, 0, 1);
const CLIENT: Ipv4Address = Ipv4Address::new(10, 0, 0, 2);

/// The default MTU of esp-radio, for an MSS of 1452.
const MTU: usize = 1492;

/// One TCP segment as it was sent.
#[derive(Debug, Clone)]
pub struct Segment {
    pub from_server: bool,
    pub syn: bool,
    pub fin: bool,
    pub rst: bool,
    pub payload: Vec<u8>,
}

#[derive(Default)]
struct Direction {
    queue: VecDeque<Vec<u8>>,
    receiver: Option<Waker>,
}

#[derive(Default)]
struct Inner {
    to_server: Direction,
    to_client: Direction,
    log: Vec<Segment>,
    drop_from_client: bool,
}

#[derive(Clone, Default)]
pub struct Wire(Rc<RefCell<Inner>>);

impl Wire {
    /// Payloads the server sent so far.
    pub fn sent_by_server(&self) -> Vec<Vec<u8>> {
        let log = &self.0.borrow().log;
        log.iter()
            .filter(|s| s.from_server && !s.payload.is_empty())
            .map(|s| s.payload.clone())
            .collect()
    }

    pub fn log(&self) -> Vec<Segment> {
        self.0.borrow().log.clone()
    }

    pub fn clear(&self) {
        self.0.borrow_mut().log.clear();
    }

    /// Loses everything the client sends from now on, ACKs included.
    pub fn cut_client(&self, cut: bool) {
        self.0.borrow_mut().drop_from_client = cut;
    }
}

struct Port {
    wire: Wire,
    server: bool,
}

struct Rx(Vec<u8>);
struct Tx(Wire, bool);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(mut self, f: F) -> R {
        f(&mut self.0)
    }
}

impl TxToken for Tx {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let r = f(&mut packet);
        let mut wire = self.0.0.borrow_mut();
        let from_server = self.1;
        let ip = (packet[0] & 15) as usize * 4;
        if packet[9] == 6 {
            let tcp = &packet[ip..];
            let flags = tcp[13];
            wire.log.push(Segment {
                from_server,
                fin: flags & 1 != 0,
                syn: flags & 2 != 0,
                rst: flags & 4 != 0,
                payload: tcp[(tcp[12] >> 4) as usize * 4..].to_vec(),
            });
        }
        if !from_server && wire.drop_from_client {
            return r;
        }
        let direction = if from_server { &mut wire.to_client } else { &mut wire.to_server };
        direction.queue.push_back(packet);
        if let Some(waker) = direction.receiver.take() {
            waker.wake();
        }
        r
    }
}

impl Driver for Port {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx;

    fn receive(&mut self, cx: &mut Context<'_>) -> Option<(Rx, Tx)> {
        let mut wire = self.wire.0.borrow_mut();
        let direction = if self.server { &mut wire.to_server } else { &mut wire.to_client };
        match direction.queue.pop_front() {
            Some(packet) => Some((Rx(packet), Tx(self.wire.clone(), self.server))),
            None => {
                direction.receiver = Some(cx.waker().clone());
                None
            }
        }
    }

    fn transmit(&mut self, _: &mut Context<'_>) -> Option<Tx> {
        Some(Tx(self.wire.clone(), self.server))
    }

    fn link_state(&mut self, _: &mut Context<'_>) -> LinkState {
        LinkState::Up
    }

    fn capabilities(&self) -> Capabilities {
        let mut caps = Capabilities::default();
        caps.max_transmission_unit = MTU;
        caps
    }

    fn hardware_address(&self) -> HardwareAddress {
        HardwareAddress::Ip
    }
}

/// Runs `client` against `server` for at most ten seconds.
pub fn simulate<T>(
    server: impl AsyncFnOnce(Stack<'_>) -> T,
    client: impl AsyncFnOnce(Stack<'_>, Wire),
) {
    fn config(address: Ipv4Address) -> Config {
        Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(address, 24),
            gateway: None,
            dns_servers: Default::default(),
        })
    }
    let wire = Wire::default();
    let (mut a, mut b) = (StackResources::<8>::new(), StackResources::<8>::new());
    let port = |server| Port { wire: wire.clone(), server };
    let (server_stack, mut server_runner) = embassy_net::new(port(true), config(SERVER), &mut a, 1);
    let (client_stack, mut client_runner) =
        embassy_net::new(port(false), config(CLIENT), &mut b, 2);
    let network = select(server_runner.run(), client_runner.run());
    let run = select3(network, server(server_stack), client(client_stack, wire.clone()));
    let outcome = block_on(with_timeout(Duration::from_secs(10), run));
    match outcome.expect("the simulation hangs") {
        Either3::Third(()) => {}
        _ => panic!("the server returned"),
    }
}
