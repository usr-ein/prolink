// SPDX-License-Identifier: GPL-3.0-only

//! Replies specific to computer-source Link Export. Wire reference:
//! chrisle/rbxport cbca3116, `docs/reference/link-testing.md`,
//! `rbl-dbserver/src/session.rs` and `rbl-link/src/blobs.rs`.
//! These are interoperability assumptions for our RX3 path, not captures
//! taken from a player running against prolink.

use prolink_proto::dbserver::{CamelotKey, MenuItem, Message, MessageKind};
use prolink_rekordbox::anlz::ExtendedCue;
use prolink_rekordbox::{AnlzFile, FourCc};

use crate::serve::{Analysis, Medium};

/// A request with its own reply, without disturbing pending menus.
pub(super) fn reply(message: &Message, medium: Option<&Medium>) -> Option<Message> {
    let tx = message.transaction_id;
    let kind = message.kind;
    let id = message.number(1).unwrap_or(0);
    let scalar = |value| Some(Message::success(tx, kind, value));
    let track = || medium?.library().tracks.get(&id);
    match kind.0 {
        0x3303 => scalar(1), // database-backed browse
        0x3008 => scalar(track().map_or(0, |t| t.tempo)),
        0x3903 | 0x3b03 => scalar(0),
        0x3a03 => scalar(medium?.library().keys.get(&id).map_or(0, |s| key_number(s))),
        0x3d03 => scalar(track().map_or(0, |t| key_number(&t.key))),
        0x2003 | 0x2103 => {
            // Use the advertised content ID first. Only fall back to a PDB
            // artwork ID if this request cannot name a track.
            let source = medium?;
            let image = source.artwork(track().map_or(id, |t| t.artwork_id));
            Message::binary_reply(tx, MessageKind::ARTWORK, kind, image, &[])
        }
        // An anonymous post-load user record. Without this reply some
        // firmware waits here before it will resume browsing.
        0x3006 => Message::binary_reply(tx, MessageKind(0x4d02), kind, vec![0; 160], &[]),
        0x2b04 => {
            let (payload, count) = cues(&medium?.analysis(id));
            Message::binary_reply(tx, MessageKind(0x4e02), kind, payload, &[count])
        }
        0x2c04 | 0x2d04 => {
            let payload = atom(message, &medium?.analysis(id)).unwrap_or_default();
            let count = u32::from(!payload.is_empty());
            Message::binary_reply(tx, MessageKind(0x4f02), kind, payload, &[count])
        }
        _ => None,
    }
}

fn key_number(name: &str) -> u32 {
    CamelotKey::parse(name).map_or(0, CamelotKey::index)
}

/// The metadata at the end of a sixteen-argument track row belongs to the
/// named track only. Other rows can happen to share its numeric ID.
pub(super) fn row(item: &MenuItem, medium: &Medium, transaction: u32) -> Vec<u8> {
    if item.flags & MenuItem::TRACK_FLAGS != 0
        && let Some(track) = medium.library().tracks.get(&item.id)
    {
        return item.encode_link_row(transaction, track.key_id, &track.key, track.tempo);
    }
    item.encode_link_row(transaction, 0, "", 0)
}

/// The request names the FourCC and file extension in little-endian
/// order. Keep the complete on-disk tag, with a padded length prefix.
fn atom(message: &Message, analysis: &Analysis) -> Option<Vec<u8>> {
    let code = FourCc(message.number(2)?.to_le_bytes());
    let file = match message.number(3)?.to_le_bytes().get(..3)? {
        b"DAT" => analysis.dat.as_ref()?,
        b"EXT" => analysis.ext.as_ref()?,
        _ => return None,
    };
    let raw = &file.tag(code)?.raw;
    let padded = raw.len().checked_next_multiple_of(4)?;
    let mut blob = u32::try_from(padded).ok()?.to_le_bytes().to_vec();
    blob.extend_from_slice(raw);
    blob.resize(padded.checked_add(4)?, 0);
    Some(blob)
}

/// Hot cues in button order, followed by memory points in stored order.
/// The latter are doubly linked by their relative index within that list.
fn cues(analysis: &Analysis) -> (Vec<u8>, u32) {
    let (mut hot, memory): (Vec<_>, Vec<_>) = analysis
        .ext
        .iter()
        .flat_map(AnlzFile::extended_cue_lists)
        .flat_map(|list| &list.cues)
        .partition(|cue| cue.hot_cue != 0);
    hot.sort_by_key(|cue| cue.hot_cue);
    let mut blob = Vec::new();
    let count = hot.len().saturating_add(memory.len());
    for cue in hot {
        append_cue(&mut blob, cue, u16::MAX, u16::MAX);
    }
    for (index, cue) in memory.iter().enumerate() {
        let previous = index
            .checked_sub(1)
            .and_then(|i| u16::try_from(i).ok())
            .unwrap_or(u16::MAX);
        let next = u16::try_from(index + 1)
            .ok()
            .filter(|_| index + 1 < memory.len())
            .unwrap_or(u16::MAX);
        append_cue(&mut blob, cue, previous, next);
    }
    (blob, u32::try_from(count).unwrap_or(u32::MAX))
}

fn append_cue(out: &mut Vec<u8>, cue: &ExtendedCue, previous: u16, next: u16) {
    let mut comment = Vec::new();
    if !cue.comment.is_empty() {
        for ch in cue.comment.chars() {
            let mut units = [0; 2];
            if comment.len() + ch.len_utf16() * 2 + 2 > usize::from(u16::MAX) {
                break;
            }
            comment.extend(
                ch.encode_utf16(&mut units)
                    .iter()
                    .flat_map(|unit| unit.to_le_bytes()),
            );
        }
        comment.extend_from_slice(&[0, 0]);
    }
    let start = out.len();
    let length = 0x7c + comment.len();
    out.extend_from_slice(&u32::try_from(length).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&[
        u8::try_from(cue.hot_cue).unwrap_or(0),
        0,
        cue.cue_type.0,
        0,
        0,
        0,
    ]);
    out.extend_from_slice(&1000_u16.to_le_bytes());
    out.extend_from_slice(&cue.time.to_le_bytes());
    out.extend_from_slice(&cue.loop_time.to_le_bytes());
    out.resize(start + 0x20, 0);
    out.extend_from_slice(&previous.to_le_bytes());
    out.extend_from_slice(&next.to_le_bytes());
    out.resize(start + 0x34, 0);
    out.push(0x56);
    out.resize(start + 0x3a, 0);
    out.push(cue.color_id);
    out.resize(start + 0x48, 0);
    out.extend_from_slice(&u16::try_from(comment.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&comment);
    out.extend_from_slice(&[
        0x2c,
        0,
        0,
        0,
        cue.hot_cue_color_index,
        cue.hot_cue_color_red,
        cue.hot_cue_color_green,
        cue.hot_cue_color_blue,
    ]);
    out.resize(start + length, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use prolink_proto::dbserver::Field;

    #[test]
    fn tag_reply_keeps_the_wire_header_and_pads_to_four_bytes() {
        let mut bytes = b"PMAI\0\0\0\x0c\0\0\0\x1b".to_vec();
        let raw = b"TEST\0\0\0\x0c\0\0\0\x0fabc";
        bytes.extend_from_slice(raw);
        let analysis = Analysis {
            dat: None,
            ext: Some(AnlzFile::parse(&bytes).unwrap()),
        };
        let query = |ext| {
            Message::new(
                1,
                MessageKind(0x2c04),
                [
                    Field::U32(0x0101_0401),
                    Field::U32(7),
                    Field::U32(u32::from_le_bytes(*b"TEST")),
                    Field::U32(u32::from_le_bytes(ext)),
                ],
            )
        };
        let blob = atom(&query(*b"EXT\0"), &analysis).unwrap();
        assert_eq!(&blob[..4], &16u32.to_le_bytes());
        assert_eq!(&blob[4..19], raw);
        assert_eq!(blob[19], 0);
        assert!(
            atom(&query(*b"DAT\0"), &analysis).is_none(),
            "do not substitute a different file"
        );
    }

    #[test]
    fn extended_hot_cue_preserves_time_label_and_rgb() {
        use prolink_rekordbox::anlz::CueType;
        let cue = ExtendedCue {
            header_len: 12,
            entry_len: 52,
            hot_cue: 2,
            cue_type: CueType::POINT,
            unknown1: [0; 3],
            time: 12_500,
            loop_time: u32::MAX,
            color_id: 0,
            unknown2: [0; 7],
            loop_numerator: 0,
            loop_denominator: 0,
            comment: "é".to_owned(),
            hot_cue_color_index: 8,
            hot_cue_color_red: 21,
            hot_cue_color_green: 42,
            hot_cue_color_blue: 63,
            trailing: Vec::new(),
        };
        let mut bytes = Vec::new();
        append_cue(&mut bytes, &cue, u16::MAX, u16::MAX);
        assert_eq!(bytes.len(), 128);
        assert_eq!(&bytes[..7], &[128, 0, 0, 0, 2, 0, 1]);
        assert_eq!(&bytes[12..16], &12_500u32.to_le_bytes());
        assert_eq!(&bytes[0x48..0x4e], &[4, 0, 0xe9, 0, 0, 0]);
        assert_eq!(&bytes[0x52..0x56], &[8, 21, 42, 63]);
    }
}
