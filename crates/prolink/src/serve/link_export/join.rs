// SPDX-License-Identifier: GPL-3.0-only

//! A single direct USB peer. Discovery and number probing follow the
//! wired computer sequence in chrisle/rbxport cbca3116, rbl-link/src/join.rs.
//! Automatic assignment beyond the two preferred numbers is deliberately
//! omitted on a dedicated RX3 cable. Stop if both are already in use.

use std::net::Ipv4Addr;
use std::time::Duration;

use prolink_proto::djl::{Body, Packet, PacketKind};
use tokio::time::Instant;

use super::wire::{self, Host};
use crate::{Error, Result};

pub(super) const STEP: Duration = Duration::from_millis(100);
const CANDIDATES: [u8; 6] = [17, 18, 41, 42, 43, 44];

#[derive(Debug)]
pub(super) enum Action {
    Wait,
    Broadcast(Packet),
    Joined { peer: Ipv4Addr, number: u8 },
}

#[derive(Debug)]
pub(super) struct Join {
    host: Host,
    deadline: Instant,
    peer: Option<Ipv4Addr>,
    taken: std::collections::BTreeSet<u8>,
    // Three discovery packets, six passes over the computer numbers.
    claims: std::vec::IntoIter<Packet>,
    running: Option<u8>,
}

impl Join {
    pub(super) fn new(host: Host, now: Instant) -> Self {
        let claims = (1..=3)
            .map(|i| host.discovery(i))
            .chain((1..=6).flat_map(|round| CANDIDATES.map(|n| host.probe(n, round))))
            .collect::<Vec<_>>()
            .into_iter();
        Self {
            host,
            peer: None,
            deadline: now + Duration::from_secs(45),
            taken: std::collections::BTreeSet::new(),
            claims,
            running: None,
        }
    }

    pub(super) fn joined(&self) -> Option<(Ipv4Addr, u8)> {
        self.peer.zip(self.running)
    }

    // A packet may wake the task before the next timer tick. Check the
    // old deadline before accepting anything that could extend the lease.
    pub(super) fn check_deadline(&self, now: Instant) -> Result<()> {
        if now >= self.deadline {
            return Err(Error::LinkExport(if self.peer.is_none() {
                "no XDJ-RX3 heard in 45 seconds. Check the USB adapter, driver and MIDI output"
            } else {
                "XDJ-RX3 stopped announcing. Check the USB connection and restart sharing"
            }));
        }
        Ok(())
    }

    pub(super) fn tick(&mut self, now: Instant) -> Result<Action> {
        self.check_deadline(now)?;
        let Some(peer) = self.peer else {
            return Ok(Action::Wait);
        };
        if self.running.is_some() {
            return Ok(Action::Wait);
        }
        if let Some(packet) = self.claims.find(|p| {
            p.body
                .device_number()
                .is_none_or(|n| !self.taken.contains(&n))
        }) {
            return Ok(Action::Broadcast(packet));
        }
        let number = [17, 18]
            .into_iter()
            .find(|n| !self.taken.contains(n))
            .ok_or(Error::LinkExport("both computer numbers are occupied"))?;
        self.running = Some(number);
        Ok(Action::Joined { peer, number })
    }

    fn note_occupied(&mut self, number: u8) -> Result<()> {
        if self.running == Some(number) {
            return Err(Error::LinkExport(
                "computer number conflict on the selected adapter",
            ));
        }
        self.taken.insert(number);
        Ok(())
    }

    pub(super) fn hear(
        &mut self,
        now: Instant,
        sender: Ipv4Addr,
        data: &[u8],
    ) -> Result<Option<Packet>> {
        self.check_deadline(now)?;
        if sender == self.host.ip
            || !sender.is_link_local()
            || sender == Ipv4Addr::new(169, 254, 255, 255)
        {
            return Ok(None);
        }
        let Ok(packet) = Packet::decode(data) else {
            return Ok(None);
        };
        if packet.subtype != 0 {
            return Ok(None);
        }
        if self.peer == Some(sender) && matches!(packet.kind().0, 7..=9 | 11) {
            return Err(Error::LinkExport(
                "RX3 disconnected or rejected the computer source",
            ));
        }
        match packet.body {
            Body::KeepAlive {
                ip,
                flags,
                device_number,
                ..
            } if ip == sender => {
                if matches!(flags, 1 | 7)
                    && device_number != 0
                    && packet.name.as_str().trim().eq_ignore_ascii_case("XDJ-RX3")
                    && self.peer.is_none_or(|peer| peer == sender)
                {
                    self.peer = Some(sender);
                    // Allow four missed two-second announcements.
                    self.deadline = now + Duration::from_secs(8);
                } else if flags == 4 {
                    self.note_occupied(device_number)?;
                }
            }
            Body::Unknown {
                kind: PacketKind::MIXER_ASSIGN,
                payload,
            } => {
                if let [number, _, 1, ..] = payload.as_slice() {
                    self.note_occupied(*number)?;
                }
            }
            Body::ClaimIp {
                device_number,
                iteration,
                ip,
                ..
            } if ip == sender && self.running == Some(device_number) => {
                return Ok(Some(wire::occupied(device_number, iteration)));
            }
            _ => {}
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prolink_proto::{DeviceName, MacAddress};

    const HOST: Host = Host {
        mac: MacAddress([1, 2, 3, 4, 5, 6]),
        ip: Ipv4Addr::new(169, 254, 5, 1),
    };
    const DECK: Host = Host {
        mac: MacAddress([6, 5, 4, 3, 2, 1]),
        ip: Ipv4Addr::new(169, 254, 5, 2),
    };

    fn announcement(name: &str) -> Vec<u8> {
        let mut packet = DECK.heartbeat(9);
        packet.name = DeviceName::new(name);
        if let Body::KeepAlive { flags, .. } = &mut packet.body {
            *flags = 7;
        }
        packet.encode()
    }

    #[test]
    fn nothing_is_sent_without_the_matching_usb_peer() {
        let now = Instant::now();
        let mut join = Join::new(HOST, now);
        let rx3 = announcement("XDJ-RX3");
        // These are deliberately RX3-shaped impostors. A stock CDJ-1000
        // has no LINK interface. Neither it nor a real network player can
        // select the RX3-specific USB computer-source path by name.
        for model in [
            "CDJ-1000",
            "CDJ-1000MK2",
            "CDJ-1000MK3",
            "CDJ-2000",
            "CDJ-2000nexus",
            "CDJ-2000NXS2",
            "CDJ-3000",
            "CDJ-3000X",
            "XDJ-700",
            "XDJ-1000",
            "XDJ-1000MK2",
            "XDJ-XZ",
            "XDJ-AZ",
        ] {
            assert_eq!(join.hear(now, DECK.ip, &announcement(model)).unwrap(), None);
            assert!(matches!(join.tick(now).unwrap(), Action::Wait), "{model}");
        }
        join.hear(now, HOST.ip, &rx3).unwrap();
        join.hear(now, Ipv4Addr::LOCALHOST, &rx3).unwrap();
        join.hear(now, Ipv4Addr::new(169, 254, 5, 3), &rx3).unwrap();
        for n in 0..rx3.len() {
            join.hear(now, DECK.ip, &rx3[..n]).unwrap();
        }
        assert!(
            matches!(join.tick(now).unwrap(), Action::Wait),
            "ignore invalid peers"
        );
        assert!(
            join.tick(now + Duration::from_secs(45)).is_err(),
            "startup must expire"
        );
    }

    #[test]
    fn a_late_announcement_cannot_revive_an_expired_source_between_ticks() {
        let now = Instant::now();
        let rx3 = announcement("XDJ-RX3");
        let mut waiting = Join::new(HOST, now);
        assert!(
            waiting
                .hear(now + Duration::from_secs(45), DECK.ip, &rx3)
                .is_err()
        );
        assert!(waiting.joined().is_none());

        let mut joined = Join::new(HOST, now);
        joined.hear(now, DECK.ip, &rx3).unwrap();
        while let Action::Broadcast(_) = joined.tick(now).unwrap() {}
        assert_eq!(joined.joined(), Some((DECK.ip, 17)));
        let on_time = now + Duration::from_millis(7999);
        joined.hear(on_time, DECK.ip, &rx3).unwrap();
        assert!(joined.tick(now + Duration::from_secs(8)).is_ok());
        let late = on_time + Duration::from_millis(8001);
        assert!(joined.hear(late, DECK.ip, &rx3).is_err());
        assert!(joined.tick(late).is_err());
    }

    #[test]
    fn computer_probe_order_and_disconnect() {
        let now = Instant::now();
        let mut join = Join::new(HOST, now);
        join.hear(now, DECK.ip, &announcement("XDJ-RX3")).unwrap();
        let mut claims = Vec::new();
        while let Action::Broadcast(packet) = join.tick(now).unwrap() {
            claims.push(packet.encode());
        }
        assert_eq!(claims.len(), 39);
        assert_eq!(&claims[0][32..], &[1, 3, 0, 44, 1, 4, 1, 2, 3, 4, 5, 6]);
        assert_eq!(
            &claims[3][32..],
            &[1, 3, 0, 50, 169, 254, 5, 1, 1, 2, 3, 4, 5, 6, 17, 1, 4, 1]
        );
        assert_eq!(&claims[38][46..], &[44, 6, 4, 1]);
        assert_eq!(join.joined(), Some((DECK.ip, 17)));
        assert_eq!(&HOST.heartbeat(17).encode()[48..], &[1, 1, 0, 0, 4, 8]);
        let reply = join
            .hear(now, DECK.ip, &DECK.probe(17, 6).encode())
            .unwrap()
            .unwrap()
            .encode();
        assert_eq!(&reply[32..], &[1, 3, 0, 39, 17, 6, 1]);
        assert!(
            join.tick(now + Duration::from_secs(8)).is_err(),
            "no stale sharing"
        );
    }

    #[test]
    fn skip_a_busy_number_and_stop_on_conflict() {
        let now = Instant::now();
        let mut join = Join::new(HOST, now);
        join.hear(now, DECK.ip, &announcement("XDJ-RX3")).unwrap();
        join.hear(now, DECK.ip, &wire::occupied(17, 1).encode())
            .unwrap();
        while let Action::Broadcast(packet) = join.tick(now).unwrap() {
            assert_ne!(packet.body.device_number(), Some(17));
        }
        assert_eq!(join.joined(), Some((DECK.ip, 18)));
        assert!(
            join.hear(now, DECK.ip, &wire::occupied(18, 1).encode())
                .is_err(),
            "conflict"
        );
    }
}
