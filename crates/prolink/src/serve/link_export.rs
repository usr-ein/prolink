// SPDX-License-Identifier: GPL-3.0-only

//! Experimental computer-source role for an XDJ-RX3 on a dedicated
//! USB Ethernet interface. The owner supplies the USB MIDI activation
//! after startup and keeps it alive only for the lifetime of the share.
//! This module never opens a MIDI port or assigns an IP address.

mod join;
mod wire;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use prolink_proto::{DISCOVERY_PORT, STATUS_PORT};
use tokio::net::UdpSocket;
use tokio::time::{Instant, MissedTickBehavior, interval};

use crate::adapters;
use crate::serve::dbserver::DbServer;
use crate::serve::medium::local_asset;
use crate::serve::nfs::NfsServer;
use crate::serve::{Medium, ServedSlot};
use crate::{Error, Interface, Result, socket};

use self::join::{Action, Join};

/// Bound services. No announcement or file access until an RX3 joins.
/// Dropping the owner closes the servers. Prefer [Self::shutdown].
#[derive(Debug)]
pub struct LinkExport {
    db: DbServer,
    nfs: NfsServer,
    transport: Transport,
}

/// One owner for both UDP timers and the identity visible to DB and NFS.
/// Local UDP traffic can be replayed against this layer without sharing files.
#[derive(Debug)]
struct Transport {
    interface: Interface,
    announce: UdpSocket,
    status: UdpSocket,
    join: Join,
    started: bool,
    device: Arc<AtomicU8>,
    peer: Arc<AtomicU32>,
    catalog: wire::Catalog,
}

// Check the classic database before opening any service. A link in a
// removable export must not select a database outside the supplied volume.
fn export_root(export: &Path) -> Result<PathBuf> {
    let root = export
        .canonicalize()
        .map_err(Error::io("resolving the USB Link Export root"))?;
    if local_asset(&root, Medium::PDB_PATH).is_none() {
        return Err(Error::LinkExport(
            "select a classic export with an export.pdb file inside the volume",
        ));
    }
    Ok(root)
}

impl LinkExport {
    /// Bind every service before signalling readiness to the USB-MIDI owner.
    /// Only a named, unambiguous wired interface and a classic export qualify.
    pub async fn start(adapter: &str, export: &Path) -> Result<Self> {
        let interface = adapters::dedicated(adapter)?;
        if !interface.is_link_local() || interface.netmask != Ipv4Addr::new(255, 255, 0, 0) {
            return Err(Error::LinkExport(
                "select the dedicated RX3 USB adapter with a 169.254.x.x/16 address",
            ));
        }
        let root = export_root(export)?;
        let medium = Arc::new(Medium::from_volume(&root, ServedSlot::USB)?);
        let catalog = wire::Catalog {
            tracks: u32::try_from(medium.track_count()).unwrap_or(u32::MAX),
            playlists: u32::try_from(medium.library().summary().playlists).unwrap_or(u32::MAX),
        };
        let device = Arc::new(AtomicU8::new(0));
        let peer = Arc::new(AtomicU32::new(0));
        let nfs = NfsServer::start_link_export(&medium, &interface, Arc::clone(&peer))?;
        let db =
            DbServer::start_link_export(medium, &interface, Arc::clone(&device), Arc::clone(&peer))
                .await?;
        let announce = socket::bind(DISCOVERY_PORT, Some(&interface))?;
        let status = socket::bind(STATUS_PORT, Some(&interface))?;
        let join = Join::new(host(&interface), Instant::now());
        let transport = Transport {
            interface,
            announce,
            status,
            join,
            started: false,
            device,
            peer,
            catalog,
        };
        Ok(Self { db, nfs, transport })
    }

    /// Run until a connection error, timeout or cancellation by the owner.
    ///
    /// Returning or dropping the running future revokes DB and file access.
    /// A session runs once. Call [Self::shutdown] to release the listeners
    /// and [Self::start] to begin a new session.
    pub async fn run(&mut self) -> Result<()> {
        self.transport.run().await
    }

    /// Revoke access first, signal departure and release the listeners.
    pub async fn shutdown(self) {
        self.transport.revoke();
        if let Some((peer, number)) = self.transport.join.joined() {
            let leave = host(&self.transport.interface).leave(number).encode();
            let _ = self
                .transport
                .announce
                .send_to(&leave, (peer, DISCOVERY_PORT))
                .await;
        }
        self.db.shutdown().await;
        self.nfs.shutdown().await;
    }
}

fn host(interface: &Interface) -> wire::Host {
    wire::Host {
        ip: interface.ip,
        mac: interface.mac,
    }
}

// The servers outlive the borrowed run future. Revoke their shared grants
// on every exit, including cancellation while awaiting a socket operation.
// Keep the joined identity so shutdown can still send the departure packet.
struct ActiveRun<'a>(&'a mut Transport);

impl Drop for ActiveRun<'_> {
    fn drop(&mut self) {
        self.0.revoke();
    }
}

impl Transport {
    fn revoke(&self) {
        self.peer.store(0, Ordering::Release);
        self.device.store(0, Ordering::Release);
    }

    async fn run(&mut self) -> Result<()> {
        if self.started {
            return Err(Error::LinkExport("start a new source to share again"));
        }
        self.started = true;
        let active = ActiveRun(self);
        active.0.run_loop().await
    }

    async fn run_loop(&mut self) -> Result<()> {
        let mut timer = interval(join::STEP);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut announcements = [0; 2048];
        let mut requests = [0; 2048];
        let mut next_status = Instant::now();
        let mut next_heartbeat = next_status;

        loop {
            tokio::select! {
                _ = timer.tick() => {
                    let now = Instant::now();
                    match self.join.tick(now)? {
                        Action::Wait => {}
                        Action::Broadcast(packet) => {
                            self.broadcast(&self.announce, DISCOVERY_PORT, &packet.encode()).await?;
                        }
                        Action::Joined { peer, number } => {
                            self.device.store(number, Ordering::Release);
                            self.peer.store(u32::from(peer), Ordering::Release);
                            self.reply(peer, &wire::greeting(number)).await?;
                            tracing::info!(%peer, number, "XDJ-RX3 joined USB Link Export");
                        }
                    }
                    if let Some((_, number)) = self.join.joined() {
                        if now >= next_heartbeat {
                            let bytes = host(&self.interface).heartbeat(number).encode();
                            self.broadcast(&self.announce, DISCOVERY_PORT, &bytes).await?;
                            next_heartbeat = now + prolink_proto::djl::KEEPALIVE_INTERVAL;
                        }
                        if now >= next_status {
                            self.broadcast(&self.status, STATUS_PORT, &wire::idle(number)).await?;
                            next_status = now + prolink_proto::status::STATUS_INTERVAL;
                        }
                    }
                }
                received = self.announce.recv_from(&mut announcements) => {
                    let (len, from) = received.map_err(Error::io("receiving USB discovery"))?;
                    if let SocketAddr::V4(addr) = from
                        && let Some(data) = announcements.get(..len)
                        && let Some(reply) = self.join.hear(Instant::now(), *addr.ip(), data)?
                    {
                        self.announce.send_to(&reply.encode(), (*addr.ip(), DISCOVERY_PORT)).await
                            .map_err(Error::io("answering a computer number probe"))?;
                    }
                }
                received = self.status.recv_from(&mut requests) => {
                    let (len, from) = received.map_err(Error::io("receiving USB status"))?;
                    self.join.check_deadline(Instant::now())?;
                    if let Some((peer, number)) = self.join.joined()
                        && from.ip() == peer
                        && let Some(data) = requests.get(..len)
                        && let Some(reply) = self.catalog.answer(number, peer, data)
                    {
                        self.reply(peer, &reply).await?;
                    }
                }
            }
        }
    }

    async fn broadcast(&self, socket: &UdpSocket, port: u16, packet: &[u8]) -> Result<()> {
        socket
            .send_to(packet, (self.interface.broadcast(), port))
            .await
            .map_err(Error::io("broadcasting on the RX3 USB adapter"))?;
        Ok(())
    }

    async fn reply(&self, peer: Ipv4Addr, packet: &[u8]) -> Result<()> {
        self.status
            .send_to(packet, (peer, STATUS_PORT))
            .await
            .map_err(Error::io("sending RX3 source details"))?;
        Ok(())
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prolink_proto::{DeviceName, MacAddress, djl::Body};
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn the_classic_database_must_resolve_inside_the_selected_volume() {
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let parent = std::env::temp_dir().join(format!("prolink-rx3-{}-{id}", std::process::id()));
        fs::create_dir(&parent).unwrap();
        let volume = parent.join("export");
        let pdb = volume.join(Medium::PDB_PATH);
        fs::create_dir_all(pdb.parent().unwrap()).unwrap();
        assert!(export_root(&volume).is_err(), "no database");
        let outside = parent.join("outside.pdb");
        fs::write(&outside, b"outside").unwrap();
        symlink(&outside, &pdb).unwrap();
        assert!(export_root(&volume).is_err(), "symlink outside the volume");
        fs::remove_file(&pdb).unwrap();
        fs::write(&pdb, b"inside").unwrap();
        assert_eq!(
            export_root(&volume).unwrap(),
            volume.canonicalize().unwrap()
        );
        fs::remove_dir_all(parent).unwrap();
    }

    async fn transport() -> Transport {
        let interface = Interface {
            name: "test".to_owned(),
            index: 1,
            ip: Ipv4Addr::LOCALHOST,
            netmask: Ipv4Addr::BROADCAST,
            mac: MacAddress([1, 2, 3, 4, 5, 6]),
        };
        Transport {
            join: Join::new(host(&interface), Instant::now()),
            started: false,
            interface,
            announce: UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap(),
            status: UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap(),
            device: Arc::new(AtomicU8::new(0)),
            peer: Arc::new(AtomicU32::new(0)),
            catalog: wire::Catalog {
                tracks: 1,
                playlists: 1,
            },
        }
    }

    #[tokio::test(start_paused = true)]
    async fn expiry_revokes_access_before_the_owner_shuts_down() {
        let mut transport = transport().await;
        let deck = wire::Host {
            ip: Ipv4Addr::new(169, 254, 5, 2),
            mac: MacAddress([6, 5, 4, 3, 2, 1]),
        };
        let mut packet = deck.heartbeat(9);
        packet.name = DeviceName::new("XDJ-RX3");
        if let Body::KeepAlive { flags, .. } = &mut packet.body {
            *flags = 7;
        }
        // Drive discovery in memory. The first real timer tick sees an expired peer.
        let now = Instant::now();
        transport.join.hear(now, deck.ip, &packet.encode()).unwrap();
        while let Action::Broadcast(_) = transport.join.tick(now).unwrap() {}
        let (peer, number) = transport.join.joined().unwrap();
        transport.device.store(number, Ordering::Release);
        transport.peer.store(u32::from(peer), Ordering::Release);
        tokio::time::advance(Duration::from_secs(9)).await;

        let error = transport.run().await.unwrap_err();
        assert!(error.to_string().contains("stopped announcing"), "{error}");
        assert_eq!(transport.peer.load(Ordering::Acquire), 0);
        assert_eq!(transport.device.load(Ordering::Acquire), 0);
        // Explicit shutdown can still send the departure packet.
        assert_eq!(transport.join.joined(), Some((peer, number)));
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_a_borrowed_run_revokes_both_server_grants() {
        let mut transport = transport().await;
        let peer = Arc::clone(&transport.peer);
        let device = Arc::clone(&transport.device);
        let mut run = Box::pin(transport.run());
        tokio::select! {
            biased;
            result = &mut run => panic!("unexpected early completion: {result:?}"),
            () = std::future::ready(()) => {}
        }
        // Model an active grant via the same handles held by the DB and NFS servers.
        device.store(17, Ordering::Release);
        peer.store(u32::from(Ipv4Addr::LOCALHOST), Ordering::Release);
        drop(run);
        assert_eq!(transport.peer.load(Ordering::Acquire), 0);
        assert_eq!(transport.device.load(Ordering::Acquire), 0);

        let retry = transport.run().await.unwrap_err();
        assert!(retry.to_string().contains("start a new source"), "{retry}");
    }
}
