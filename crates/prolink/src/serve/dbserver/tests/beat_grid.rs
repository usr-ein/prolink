// SPDX-License-Identifier: GPL-3.0-only

//! These synthetic edits check how our server replies to GET_BEAT_GRID.
//! A matched deck capture is still needed to settle how hardware handles them.

use super::*;
use crate::serve::medium::Analysis;
use prolink_rekordbox::{AnlzFile, FourCc};

/// A one-tag ANLZ file with a 28-byte PMAI header.
fn file(tag: &[u8]) -> AnlzFile {
    let mut bytes = b"PMAI".to_vec();
    bytes.extend(28u32.to_be_bytes());
    bytes.extend((28 + u32::try_from(tag.len()).expect("small tag")).to_be_bytes());
    bytes.resize(28, 0);
    bytes.extend(tag);
    AnlzFile::parse(&bytes).expect("synthetic analysis")
}

/// Two consecutive downbeats make it visible if a negative preroll is dropped.
/// The mirror anchors and sum use the raw milliseconds even on an edited grid.
fn medium(shift_ms: i16, first_fraction_us: Option<u16>, middle_ms: u32) -> Medium {
    let first = hex("0001 31c4 00000064");
    let last = hex("0002 3200 00000412");
    let mut dat = b"PQTZ".to_vec();
    dat.extend(hex("00000018 00000030 00000000 0008"));
    dat.extend(shift_ms.to_be_bytes());
    dat.extend(3u32.to_be_bytes());
    dat.extend(&first);
    dat.extend(hex("0001 31c4"));
    dat.extend(middle_ms.to_be_bytes());
    dat.extend(&last);

    let mut ext = b"PQT2".to_vec();
    if let Some(fraction) = first_fraction_us {
        ext.extend(hex("00000038 0000003e 00000000 02000002 00000000"));
        ext.extend(first);
        ext.extend(last);
        ext.extend(3u32.to_be_bytes());
        let sum = (1 + 12_740 + 100) + (1 + 12_740 + middle_ms) + (2 + 12_800 + 1_042);
        ext.extend(sum.to_be_bytes());
        ext.extend([0; 8]);
        ext.extend(fraction.to_be_bytes());
        ext.extend([0; 4]);
    } else {
        // Desktop edits can clear the whole mirror, including its anchors.
        ext.extend(hex("00000038 00000038 00000000 02000002"));
        ext.resize(56, 0);
    }

    let mirror = file(&ext);
    let tag = mirror.tag(FourCc::PQT2).expect("mirror tag");
    assert_eq!(
        tag.payload().len(),
        if first_fraction_us.is_some() { 6 } else { 0 }
    );
    let parsed = Analysis {
        dat: Some(file(&dat)),
        ext: Some(mirror),
    };
    assert_eq!(parsed.payload(FourCc::PQTZ).len(), 24);
    let medium = Medium::synthetic(ServedSlot::USB, other_library(), "DJ");
    medium.seed_analysis(1, parsed);
    medium
}

fn check_reply(request: &Message, reply: &Message, clock: Option<u32>, middle_ms: u32) {
    assert_eq!(reply.transaction_id, request.transaction_id);
    assert_eq!(reply.kind.0, 0x4602);
    assert_eq!(reply.args.len(), 5);
    assert_eq!(reply.number(0), Some(0x2204), "echo the request type");
    assert_eq!(reply.number(1), Some(0));
    assert_eq!(reply.number(2), Some(20 + 3 * 16));
    assert_eq!(
        reply.number(4),
        Some(0),
        "one zero after the binary argument"
    );
    let blob = reply.blob(3).expect("populated grid");
    assert_eq!(blob.len(), 68);
    assert_eq!(&blob[..16], hex("00000800 03000000 30000000 01000000"));
    assert_ne!(&blob[16..20], &[0; 4], "the uptime word must be nonzero");
    if let Some(word) = clock {
        assert_eq!(&blob[16..20], word.to_le_bytes(), "uptime word");
    }
    let expected = [
        (1u16, 12_740u16, 100),
        (1, 12_740, middle_ms),
        (2, 12_800, 1_042),
    ];
    for (i, (bar, tempo, ms)) in expected.into_iter().enumerate() {
        let at = 20 + 16 * i;
        assert_eq!(&blob[at..at + 2], bar.to_le_bytes(), "beat {i} bar");
        assert_eq!(&blob[at + 2..at + 4], tempo.to_le_bytes(), "beat {i} tempo");
        assert_eq!(&blob[at + 4..at + 8], ms.to_le_bytes(), "beat {i} raw ms");
        assert_eq!(&blob[at + 8..at + 16], &[0xff; 8], "beat {i} padding");
    }
}

#[test]
fn edited_grids_keep_the_raw_records_and_the_complete_reply_envelope() {
    let request = menu(MessageKind::GET_BEAT_GRID, &[1]);
    // With -166 ms and 999 us the first effective time is -65,001 us.
    // Its raw record must still be present at index zero, at 100 ms.
    for (shift, fraction, middle_ms) in [
        (0, Some(0), 571),
        (414, Some(0), 571),
        (-166, Some(0), 571),
        (-166, Some(999), 571),
        (-166, Some(999), 572),
        (-166, None, 571),
    ] {
        let track = medium(shift, fraction, middle_ms);
        for (ms, ticks) in [(0, 0), (1_250, 50_000)] {
            let bytes = analysis::reply(&request, Some(&track), Duration::from_millis(ms))
                .expect("binary request")
                .encode();
            let (reply, used) = Message::decode(&bytes).expect("decode a complete grid");
            assert_eq!(used, bytes.len());
            check_reply(&request, &reply, Some(0x0600_0000 + ticks), middle_ms);
        }
        // Exercise slot selection and session framing with the live clock too.
        let replies = ask(
            &mut Session::default(),
            &shared([Arc::new(track)]),
            &request,
        );
        assert_eq!(replies.len(), 1);
        check_reply(&request, &replies[0], None, middle_ms);
    }
}
