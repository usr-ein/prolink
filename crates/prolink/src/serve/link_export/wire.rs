// SPDX-License-Identifier: GPL-3.0-only

//! Computer-specific packets on the USB Ethernet link. Reference for the
//! packet layouts and opaque bytes below (including the "detected" bit):
//! chrisle/rbxport cbca3116, crates/rbl-prolink/src/lib.rs and the RX3
//! observations in docs/reference/link-testing.md. Reuse the player's DJL
//! codec, but never its media template, settings size or master logic.

use std::net::Ipv4Addr;

use prolink_proto::djl::{AssignmentMode, Body, Packet, PacketKind};
use prolink_proto::status::MediaQuery;
use prolink_proto::{DeviceKind, DeviceName, MAGIC, MacAddress};

const NAME: &str = "rekordbox";

fn announce(body: Body) -> Packet {
    Packet::new(
        DeviceName::new(NAME),
        DeviceKind::REKORDBOX_OR_CDJ3000,
        body,
    )
}

/// The USB network identity stays constant even when the number changes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Host {
    pub ip: Ipv4Addr,
    pub mac: MacAddress,
}

impl Host {
    pub(super) fn discovery(self, iteration: u8) -> Packet {
        announce(Body::ClaimMac {
            iteration,
            flags: 4,
            mac: self.mac,
        })
    }

    pub(super) fn probe(self, device_number: u8, iteration: u8) -> Packet {
        announce(Body::ClaimIp {
            ip: self.ip,
            mac: self.mac,
            device_number,
            iteration,
            role: 4,
            assignment_mode: AssignmentMode::AUTO,
        })
    }

    pub(super) fn heartbeat(self, device_number: u8) -> Packet {
        announce(Body::KeepAlive {
            device_number,
            was_first_on_network: 1,
            mac: self.mac,
            ip: self.ip,
            peer_count: 1,
            pad_31: [1, 0, 0],
            flags: 4,
            trailing: 8,
        })
    }

    pub(super) fn leave(self, device_number: u8) -> Packet {
        announce(Body::NumberConflict {
            device_number,
            ip: self.ip,
        })
    }
}

/// A computer replies with 03 and the probe's iteration, unlike a CDJ.
pub(super) fn occupied(number: u8, iteration: u8) -> Packet {
    let mut packet = announce(Body::Unknown {
        kind: PacketKind::MIXER_ASSIGN,
        payload: vec![number, iteration, 1],
    });
    packet.stype = 0x27;
    packet
}

fn status(kind: u8, revision: u8, number: u8) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.push(kind);
    bytes.extend(DeviceName::new(NAME).0);
    bytes.extend([1, revision, number]);
    bytes
}

pub(super) fn greeting(number: u8) -> Vec<u8> {
    let mut packet = status(0x16, 1, number);
    packet.resize(48, 0);
    packet
}

/// Idle, invalid tempo, never a beat master. RX3 status kind 29 shares
/// its number with mixer status but does not share the CDJ structure.
pub(super) fn idle(number: u8) -> Vec<u8> {
    let mut packet = status(0x29, 1, number);
    packet.extend([
        0, 56, number, 0, 0, 0xc0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 9, 0xff, 0,
    ]);
    packet
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Catalog {
    pub tracks: u32,
    pub playlists: u32,
}

impl Catalog {
    /// Only the joined RX3 can request these. Do not follow a return
    /// address embedded in an incoming datagram to a different host.
    pub(super) fn answer(self, number: u8, peer: Ipv4Addr, data: &[u8]) -> Option<Vec<u8>> {
        if !data.starts_with(&MAGIC) || data.len() < 36 {
            return None;
        }
        match *data.get(10)? {
            0x10 => {
                let mut identity = status(0x11, 1, number);
                identity.extend([1, 4, number, 1, 0, 0]);
                identity.extend("Recordbox".encode_utf16().flat_map(u16::to_be_bytes));
                identity.resize(296, 0);
                Some(identity)
            }
            0x30 => {
                // RX3 SOURCE stays empty until the PC media is detected.
                let mut property = status(0x31, 3, number);
                property.extend([0, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
                Some(property)
            }
            0x05 => {
                let query = MediaQuery::parse(data).ok()?;
                if query.target.get() != number
                    || query.requester_ip != peer
                    || !matches!(query.slot.0, 3 | 4)
                {
                    return None;
                }
                let mut media = status(0x06, 1, number);
                media.extend([0, 0x9c, 0, 0, 0, number, 0, 0, 0, query.slot.0]);
                media.extend(NAME.encode_utf16().flat_map(u16::to_be_bytes));
                media.resize(0xa4, 0);
                media.extend(self.tracks.to_be_bytes());
                media.extend([0, 0, 1, 1]);
                media.extend(self.playlists.to_be_bytes());
                media.resize(0xc0, 0);
                Some(media)
            }
            0x46 if data.len() >= 40 => {
                // PC settings are 72 bytes with a 32-byte block. The
                // waveform defaults here are full overview, blue, centred.
                let mut settings = status(0x47, 1, number);
                settings.extend([0, 36, number, 4, 0, 0]);
                settings.extend([
                    0x12, 0x34, 0x56, 0x78, 0, 0, 0, 1, 1, 2, 1, 1, 1, 1, 0, 0, 2,
                ]);
                settings.resize(72, 0);
                Some(settings)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prolink_proto::{DeviceNumber, Slot};

    const PEER: Ipv4Addr = Ipv4Addr::new(169, 254, 1, 41);
    const CATALOG: Catalog = Catalog {
        tracks: 0x1234,
        playlists: 9,
    };

    #[test]
    fn computer_identity_and_detected_property_are_distinct() {
        let mut request = status(0x30, 3, 9);
        request.extend([0, 0]);
        let reply = CATALOG.answer(17, PEER, &request).unwrap();
        assert_eq!(&reply[..11], b"Qspt1WmJOL\x31");
        assert_eq!(&reply[31..], &[1, 3, 17, 0, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
        for n in 0..request.len() {
            assert_eq!(CATALOG.answer(17, PEER, &request[..n]), None);
        }
        request[10] = 0x10;
        let reply = CATALOG.answer(18, PEER, &request).unwrap();
        assert_eq!(reply.len(), 296);
        assert_eq!(
            &reply[31..44],
            &[1, 1, 18, 1, 4, 18, 1, 0, 0, 0, b'R', 0, b'e']
        );
        assert_eq!(greeting(17).len(), 48);
        assert_eq!(idle(17).len(), 56);
        request[10] = 0x46;
        request.resize(40, 0);
        assert_eq!(CATALOG.answer(17, PEER, &request).unwrap().len(), 72);
    }

    #[test]
    fn counts_and_return_address_are_for_the_joined_source_only() {
        for slot in [3, 4, 1] {
            let request = MediaQuery {
                requester: DeviceNumber::new(9).unwrap(),
                requester_ip: PEER,
                target: DeviceNumber::new(17).unwrap(),
                slot: Slot(slot),
            }
            .encode(DeviceName::new("XDJ-RX3"));
            assert_eq!(CATALOG.answer(18, PEER, &request), None);
            assert_eq!(CATALOG.answer(17, Ipv4Addr::LOCALHOST, &request), None);
            let answer = CATALOG.answer(17, PEER, &request);
            if slot == 1 {
                assert_eq!(answer, None);
                continue;
            }
            let reply = answer.unwrap();
            assert_eq!(reply.len(), 192);
            assert_eq!(&reply[36..44], &[0, 0, 0, 17, 0, 0, 0, slot]);
            assert_eq!(
                &reply[164..176],
                &[0, 0, 0x12, 0x34, 0, 0, 1, 1, 0, 0, 0, 9]
            );
        }
    }
}
