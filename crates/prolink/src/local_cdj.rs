// SPDX-License-Identifier: GPL-3.0-only

//! Experimental same-computer peer for rekordbox in EXPORT mode.
//!
//! All destinations and the UDP source are IPv4 loopback. This is deliberately
//! separate from the real LAN player and from the self-contained Test Deck.
//! Pressing LINK in rekordbox can expose its library on other interfaces.
//! Stopping this simulation cannot switch LINK off in the other application.

use std::fmt;
use std::net::Ipv4Addr;
use std::time::Duration;

use prolink_proto::dbserver::PORT_QUERY_PORT;
use prolink_proto::djl::{Body, KEEPALIVE_INTERVAL, Packet};
use prolink_proto::status::{CdjStatus, STATUS_INTERVAL};
use prolink_proto::{DISCOVERY_PORT, STATUS_PORT};
use tokio::net::UdpSocket;
use tokio::time::{self, MissedTickBehavior};

use crate::consume::{DbClient, DbConfig};
use crate::{BrowsableDeviceNumber, DeviceKind, DeviceName, DeviceNumber, MacAddress, Slot};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const PLAYER: u8 = 2;
const NAME: &str = "Prolink Test Deck";
const WAIT: Duration = Duration::from_secs(2);

/// The complete UI report. No library names, menu rows or files are returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The first idle status and announcement were sent. No peer is implied.
    Started,
    /// The local service returned its root menu and the client disconnected.
    Linked {
        /// Device number reported by the database server.
        server: u8,
        /// Number of root entries received.
        categories: usize,
    },
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started => write!(
                f,
                "Sending idle player {PLAYER} on loopback. Check LINK in rekordbox EXPORT mode."
            ),
            Self::Linked { server, categories } => write!(
                f,
                "Server {server} returned {categories} top-level categories. Database session closed."
            ),
        }
    }
}

// Only tests substitute ephemeral ports. No address or port is accepted from a UI.
#[derive(Clone, Copy)]
struct Ports {
    discovery: u16,
    status: u16,
    query: u16,
}

/// Announce idle player 2 to the application on this computer for 5–120 seconds.
///
/// With `root_count` off this only sends local UDP packets. Opting in also
/// waits for a local LINK service and asks for the root categories once.
/// Drop the future to stop immediately. No background task survives cancellation.
/// The caller is responsible for disconnecting LINK in rekordbox.
pub async fn run(
    seconds: u16,
    root_count: bool,
    emit: impl FnMut(Event),
) -> Result<(), &'static str> {
    if !(5..=120).contains(&seconds) {
        return Err("Choose a duration from 5 to 120 seconds.");
    }
    let ports = Ports {
        discovery: DISCOVERY_PORT,
        status: STATUS_PORT,
        query: PORT_QUERY_PORT,
    };
    session(
        ports,
        Duration::from_secs(u64::from(seconds)),
        root_count,
        emit,
    )
    .await
}

async fn session(
    ports: Ports,
    duration: Duration,
    root_count: bool,
    mut emit: impl FnMut(Event),
) -> Result<(), &'static str> {
    let sender = UdpSocket::bind((LOCAL, 0))
        .await
        .map_err(|_| "Cannot open the local Virtual CDJ socket.")?;
    let number = DeviceNumber::new(PLAYER).ok_or("Invalid player number.")?;
    let name = DeviceName::new(NAME);
    let announcement = Packet::new(
        name,
        DeviceKind::CDJ,
        Body::KeepAlive {
            device_number: PLAYER,
            was_first_on_network: PLAYER,
            mac: MacAddress([2, 0, 0, 0, 0, PLAYER]),
            ip: LOCAL,
            peer_count: 1,
            pad_31: [0; 3],
            flags: DeviceKind::CDJ.role(),
            trailing: 0,
        },
    )
    .encode();
    let mut status = time::interval(STATUS_INTERVAL);
    let mut keepalive = time::interval(KEEPALIVE_INTERVAL);
    status.set_missed_tick_behavior(MissedTickBehavior::Skip);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut counter = 0_u32;
    let mut waiting = root_count;
    let check = probe(ports.query);
    let stop = time::sleep(duration);
    tokio::pin!(check, stop);
    loop {
        tokio::select! {
            biased;
            () = &mut stop => return if waiting {
                Err("No root menu received before timeout. Check LINK in rekordbox EXPORT mode.")
            } else { Ok(()) },
            _ = keepalive.tick() => {
                sender.send_to(&announcement, (LOCAL, ports.discovery)).await
                    .map_err(|_| "Could not announce the local player.")?;
            }
            _ = status.tick() => {
                counter = counter.wrapping_add(1);
                let idle = CdjStatus::builder().name(name).device_number(number)
                    .firmware("0.71").link_available(true).packet_counter(counter).build();
                sender.send_to(idle.as_bytes(), (LOCAL, ports.status)).await
                    .map_err(|_| "Could not send idle player status.")?;
                if counter == 1 {
                    emit(Event::Started);
                }
            }
            result = &mut check, if waiting => {
                emit(result?);
                waiting = false;
            }
        }
    }
}

// In the Windows 7.3.0 trial the port query service existed before LINK was
// pressed and replied with 65535. Never follow that sentinel, a privileged
// port, or a reference back to the query service itself.
async fn probe(query: u16) -> Result<Event, &'static str> {
    let port = loop {
        time::sleep(Duration::from_secs(1)).await;
        let Ok(port) = DbClient::query_port_at(LOCAL, query, WAIT).await else {
            continue;
        };
        if port == u16::MAX {
            continue;
        }
        if port < 1024 || port == query {
            return Err("Unexpected local database port.");
        }
        break port;
    };
    let device = BrowsableDeviceNumber::new(PLAYER).ok_or("Invalid player number.")?;
    let config = DbConfig {
        connect_timeout: WAIT,
        request_timeout: WAIT,
        ..DbConfig::default()
    };
    let mut client = DbClient::connect_at(LOCAL, port, device, config)
        .await
        .map_err(|_| "Local LINK introduction failed.")?;
    let server = client.server().get();
    let rows = client.root_menu(Slot::REKORDBOX).await;
    let _ = client.close().await;
    let categories = rows
        .map_err(|_| "The local service did not return a valid root menu.")?
        .len();
    Ok(Event::Linked { server, categories })
}

#[cfg(test)]
mod tests {
    use super::*;
    use prolink_proto::dbserver::{Message, MessageKind, PORT_QUERY, PREAMBLE};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn peers() -> (Ports, UdpSocket, UdpSocket, TcpListener) {
        let announcement = UdpSocket::bind((LOCAL, 0)).await.unwrap();
        let status = UdpSocket::bind((LOCAL, 0)).await.unwrap();
        let query = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let ports = Ports {
            discovery: announcement.local_addr().unwrap().port(),
            status: status.local_addr().unwrap().port(),
            query: query.local_addr().unwrap().port(),
        };
        (ports, announcement, status, query)
    }

    #[tokio::test]
    async fn reject_invalid_duration_before_start() {
        for seconds in [0, 4, 121, u16::MAX] {
            assert!(
                run(seconds, true, |_| panic!("should stay idle"))
                    .await
                    .is_err(),
                "duration {seconds} is outside the allowed range"
            );
        }
    }

    #[tokio::test]
    async fn default_is_idle_loopback_with_no_database_access() {
        let (ports, discovery, status, query) = peers().await;
        let mut events = Vec::new();
        let trial = session(ports, Duration::from_millis(1300), false, |e| {
            events.push(e);
        });
        tokio::select! {
            incoming = query.accept() => panic!("unexpected database connection {incoming:?}"),
            result = trial => result.unwrap(),
        }
        assert_eq!(events, [Event::Started], "sending alone never implies LINK");
        let mut buffer = [0; 2048];
        let (n, source) = discovery.try_recv_from(&mut buffer).unwrap();
        assert_eq!(source.ip(), LOCAL);
        let frame = Packet::decode(&buffer[..n]).unwrap();
        assert_eq!(frame.body.device_number(), Some(PLAYER));
        assert_eq!(frame.body.ip(), Some(LOCAL));
        for counter in 1..=2 {
            let (n, origin) = status.try_recv_from(&mut buffer).unwrap();
            assert_eq!(origin, source);
            let idle = CdjStatus::parse(&buffer[..n]).unwrap();
            assert_eq!(idle.sender(), DeviceNumber::new(PLAYER));
            assert_eq!(idle.track_id(), 0, "no media loaded");
            assert!(idle.link_available(), "mark LINK available");
            assert_eq!(idle.packet_counter(), Some(counter));
        }
    }

    #[tokio::test]
    async fn missing_link_fails_an_explicit_check() {
        let (ports, _a, _s, _query) = peers().await;
        let mut events = Vec::new();
        let result = session(ports, Duration::from_millis(50), true, |e| events.push(e)).await;
        assert!(result.is_err(), "a timeout is not a successful probe");
        assert_eq!(events, [Event::Started]);
    }

    #[tokio::test]
    async fn waits_for_link_counts_once_and_disconnects() {
        let (ports, _a, _s, query) = peers().await;
        let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let mut events = Vec::new();
        let peer = async {
            for port in [u16::MAX, server.local_addr().unwrap().port()] {
                let (mut lookup, _) = query.accept().await.unwrap();
                let mut request = [0; PORT_QUERY.len()];
                lookup.read_exact(&mut request).await.unwrap();
                assert_eq!(request, PORT_QUERY);
                lookup.write_all(&port.to_be_bytes()).await.unwrap();
            }
            let (mut stream, _) = server.accept().await.unwrap();
            let mut opening = PREAMBLE.to_vec();
            opening
                .extend(Message::introduce(BrowsableDeviceNumber::new(PLAYER).unwrap()).encode());
            let mut buf = vec![0; opening.len()];
            stream.read_exact(&mut buf).await.unwrap();
            assert_eq!(buf, opening);
            let mut reply = PREAMBLE.to_vec();
            reply.extend(Message::introduce_reply(DeviceNumber::new(17).unwrap()).encode());
            stream.write_all(&reply).await.unwrap();
            let mut root = [0; 47];
            stream.read_exact(&mut root).await.unwrap();
            let (request, _) = Message::decode(&root).unwrap();
            assert_eq!(request.kind, MessageKind::MENU_ROOT);
            let ok = Message::success(request.transaction_id, request.kind, 0);
            stream.write_all(&ok.encode()).await.unwrap();
            let mut goodbye = Vec::new();
            stream.read_to_end(&mut goodbye).await.unwrap();
            assert_eq!(goodbye, Message::disconnect().encode(), "root only");
            tokio::select! {
                _ = query.accept() => panic!("repeated a completed probe"),
                () = time::sleep(Duration::from_millis(1100)) => (),
            }
        };
        let trial = session(ports, Duration::from_secs(4), true, |e| events.push(e));
        time::timeout(Duration::from_secs(7), async {
            let (result, ()) = tokio::join!(trial, peer);
            result.unwrap();
        })
        .await
        .unwrap();
        assert_eq!(
            events,
            [
                Event::Started,
                Event::Linked {
                    server: 17,
                    categories: 0
                }
            ]
        );
    }
}
