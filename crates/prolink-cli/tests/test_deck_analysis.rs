// SPDX-License-Identifier: GPL-3.0-only

//! Drive the CLI over ephemeral loopback ports. The classic catalog is the
//! repository's existing fixture. All audio and analysis files are synthetic.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use prolink_rekordbox::Library;

type BoxedError = Box<dyn std::error::Error + Send + Sync>;

fn deck(root: Option<&Path>, args: &[&str]) -> Result<Output, BoxedError> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_prolink"));
    cmd.env_remove("RUST_LOG").arg("test-deck");
    if let Some(root) = root {
        cmd.arg(root);
    }
    Ok(cmd.args(args).output()?)
}

fn report(root: Option<&Path>, args: &[&str]) -> Result<String, BoxedError> {
    let output = deck(root, args)?;
    assert!(
        output.status.success(),
        "Test Deck failed with {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout)?;
    assert!(text.contains("Test Deck on loopback"), "{text}");
    Ok(text)
}

fn check_audio(text: &str, size: u64) {
    assert!(
        text.contains(&format!("Audio size  {size} bytes")),
        "{text}"
    );
    let last = size - 4096;
    let reads: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("NFS read"))
        .collect();
    assert_eq!(
        reads,
        [0, last / 2, last].map(|offset| format!("NFS read    4096 bytes at offset {offset}")),
        "expected start, middle and end reads"
    );
}

#[test]
fn demo_browses_finds_and_reads_the_selected_track() -> Result<(), BoxedError> {
    let tracks = report(None, &["--demo"])?;
    assert!(tracks.contains("Showing 3 of 3 entries"), "{tracks}");
    let found = report(None, &["--demo", "--search", "night"])?;
    assert!(found.contains("Showing 1 of 1 entries"), "{found}");
    assert!(found.contains("track  2  Night Bus"), "{found}");
    let empty = report(None, &["--demo", "--search", "absent"])?;
    assert!(empty.contains("Showing 0 of 0 entries"), "{empty}");
    let folder = report(None, &["--demo", "--folder", "0"])?;
    assert!(folder.contains("playlist  1  Demo set"), "{folder}");
    let playlist = report(None, &["--demo", "--playlist", "1"])?;
    let rows: Vec<_> = playlist
        .lines()
        .filter(|line| line.starts_with("track "))
        .collect();
    assert_eq!(
        rows,
        [
            "track  2  Night Bus",
            "track  1  First Light",
            "track  3  Last Train"
        ]
    );
    let loaded = report(None, &["--demo", "--track", "2"])?;
    assert!(loaded.contains("Night Bus"), "{loaded}");
    check_audio(&loaded, 44 + 2 * 44_100 * 2);
    Ok(())
}

#[test]
fn the_source_and_query_must_be_unambiguous() -> Result<(), BoxedError> {
    for args in [
        &[][..],
        &["--demo", "."],
        &["--demo", "--search", "bus", "--track", "2"],
        &["--demo", "--folder", "0", "--playlist", "1"],
        &["--demo", "--track", "99"],
    ] {
        assert!(
            !deck(None, args)?.status.success(),
            "unexpected success for {args:?}"
        );
    }
    Ok(())
}

// The known paths of track 1 in testdata/export.pdb. Never use a filename
// supplied by the database as a destination for a filesystem write.
const AUDIO: &str =
    "Contents/Anf _ Priori _ Dust-e-1/Mauna Kea/4 - Anf, Priori, Dust-e-1 - Mary Lynne.mp3";
const ANALYSIS: &str = "PIONEER/USBANLZ/P02E/0002B5FE/ANLZ0000.DAT";
const SIZE: u64 = 16_400_232;

struct Export(PathBuf);

impl Export {
    fn new() -> Result<Self, BoxedError> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let name = format!("prolink-analysis-{}-{nonce}", std::process::id());
        let root = std::env::temp_dir().join(name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&root)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A 28-byte PMAI header, three 120 BPM beats and a single hot cue.
fn analysis(shift_ms: i16) -> Vec<u8> {
    let mut dat = b"PMAI".to_vec();
    dat.extend(28u32.to_be_bytes());
    dat.extend((28u32 + 48 + 80).to_be_bytes());
    dat.resize(28, 0);

    dat.extend(b"PQTZ");
    dat.extend(24u32.to_be_bytes());
    dat.extend(48u32.to_be_bytes());
    dat.extend(0u32.to_be_bytes());
    dat.extend(8u16.to_be_bytes());
    dat.extend(shift_ms.to_be_bytes());
    dat.extend(3u32.to_be_bytes());
    for (beat, ms) in [(1u16, 100u32), (2, 600), (3, 1_100)] {
        dat.extend(beat.to_be_bytes());
        dat.extend(12_000u16.to_be_bytes());
        dat.extend(ms.to_be_bytes());
    }

    dat.extend(b"PCOB");
    dat.extend(24u32.to_be_bytes());
    dat.extend(80u32.to_be_bytes());
    dat.extend(1u32.to_be_bytes()); // hot cue list
    dat.extend(0u16.to_be_bytes());
    dat.extend(1u16.to_be_bytes()); // one PCPT
    dat.extend(0u32.to_be_bytes()); // no memory cues

    dat.extend(b"PCPT");
    dat.extend(12u32.to_be_bytes());
    dat.extend(56u32.to_be_bytes());
    dat.extend(1u32.to_be_bytes()); // hot cue A
    dat.extend(1u32.to_be_bytes()); // active
    dat.extend(0x0010_0000u32.to_be_bytes());
    dat.extend([0xff; 4]); // first and last cue
    dat.extend([1, 0, 3, 0xe8]); // point
    dat.extend(600u32.to_be_bytes());
    dat.extend(u32::MAX.to_be_bytes()); // no loop
    dat.extend([0; 16]);
    dat
}

fn response_sizes(root: &Path, cues: usize, beats: usize) -> Result<(), BoxedError> {
    let text = report(Some(root), &["--track", "1"])?;
    check_audio(&text, SIZE);
    assert!(
        text.contains(&format!("Cue data    {cues} bytes")),
        "{text}"
    );
    assert!(
        text.contains(&format!("Beat grid   {beats} bytes")),
        "{text}"
    );
    Ok(())
}

#[test]
fn classic_export_requires_a_catalog_and_a_local_audio_file() -> Result<(), BoxedError> {
    let export = Export::new()?;
    let root = &export.0;
    let folder = root.join("PIONEER/rekordbox");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("exportLibrary.db"), b"OneLibrary alone")?;
    let missing = deck(Some(root), &[])?;
    assert!(!missing.status.success(), "a classic catalog is required");
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("OneLibrary"),
        "explain unsupported exports"
    );
    fs::copy(catalog(), folder.join("export.pdb"))?;
    let browse = report(Some(root), &[])?;
    assert!(browse.contains("Showing 500 of "), "{browse}");
    assert!(
        !deck(Some(root), &["--track", "1"])?.status.success(),
        "missing media must fail a test load"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn the_catalog_and_audio_may_not_resolve_outside_the_export() -> Result<(), BoxedError> {
    use std::os::unix::fs::symlink;

    let export = Export::new()?;
    let root = &export.0;
    let pdb = root.join("PIONEER/rekordbox/export.pdb");
    fs::create_dir_all(pdb.parent().ok_or("missing catalog directory")?)?;
    symlink(catalog(), &pdb)?;
    let err = deck(Some(root), &[])?;
    assert!(!err.status.success(), "catalog link escaped the export");
    fs::remove_file(&pdb)?;
    fs::copy(catalog(), &pdb)?;
    let audio = root.join(AUDIO);
    fs::create_dir_all(audio.parent().ok_or("missing audio directory")?)?;
    let other = Export::new()?;
    let outside = other.0.join("outside.mp3");
    fs::File::create_new(&outside)?.set_len(SIZE)?;
    symlink(&outside, audio)?;
    let err = deck(Some(root), &["--track", "1"])?;
    assert!(!err.status.success(), "audio link escaped the export");
    assert!(
        String::from_utf8_lossy(&err.stderr).contains("inside the export"),
        "explain rejection of the audio path"
    );
    Ok(())
}

fn catalog() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/export.pdb")
}

#[test]
fn test_deck_reports_missing_populated_and_edited_analysis() -> Result<(), BoxedError> {
    let catalog = fs::read(catalog())?;
    let library = Library::parse(&catalog)?;
    let track = library.tracks.get(&1).ok_or("missing fixture track")?;
    assert_eq!(track.file_path.strip_prefix('/'), Some(AUDIO));
    assert_eq!(track.analyze_path.strip_prefix('/'), Some(ANALYSIS));
    assert_eq!(u64::from(track.file_size), SIZE);

    let export = Export::new()?;
    let root = &export.0;
    fs::create_dir_all(root.join("PIONEER/rekordbox"))?;
    fs::write(root.join("PIONEER/rekordbox/export.pdb"), &catalog)?;
    let audio = root.join(AUDIO);
    fs::create_dir_all(audio.parent().ok_or("missing audio directory")?)?;
    fs::File::create_new(audio)?.set_len(SIZE)?;
    response_sizes(root, 0, 0)?;

    let dat = root.join(ANALYSIS);
    fs::create_dir_all(dat.parent().ok_or("missing analysis directory")?)?;
    // The shift puts the first beat before zero. It still occupies one full
    // wire record. The probe reports the cue records blob only (36 bytes per
    // cue), and the 20-byte grid prefix plus 16 bytes per raw beat.
    for shift in [0, -166] {
        let contents = analysis(shift);
        fs::write(&dat, &contents)?;
        response_sizes(root, 36, 20 + 3 * 16)?;
        assert_eq!(fs::read(&dat)?, contents);
    }
    assert_eq!(
        fs::read(root.join("PIONEER/rekordbox/export.pdb"))?,
        catalog
    );
    Ok(())
}
