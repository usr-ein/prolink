// SPDX-License-Identifier: GPL-3.0-only

//! Exercise dbserver and NFS without claiming a player number. Both ends
//! use ephemeral ports on IPv4 loopback. A browse needs no file server.
//! On a test load only the selected audio file goes into the NFS tree.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::net::Ipv4Addr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use prolink::consume::{Analysis, DbClient, DbConfig, NfsClient};
use prolink::serve::dbserver::{DbServer, DbServerConfig};
use prolink::serve::nfs::NfsServer;
use prolink::serve::{Medium, ServedSlot, Vfs};
use prolink::{BrowsableDeviceNumber, Slot};
use prolink_proto::dbserver::{ItemType, SortOrder, unwrap_menu_label};
use prolink_rekordbox::{Container, Library, Playlist, Track};

use crate::BoxedError;

const MAX_ROWS: usize = 500;
const SAMPLE: u64 = 4096;
const PROBE_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, clap::Args)]
pub(super) struct Args {
    /// Directory containing PIONEER/rekordbox/export.pdb.
    #[arg(required_unless_present = "demo", conflicts_with = "demo")]
    export: Option<PathBuf>,
    /// Use three synthetic tracks in memory without opening a USB export.
    #[arg(long)]
    demo: bool,
    /// Show matching track titles. Listings stop at 500 rows.
    #[arg(long, conflicts_with_all = ["playlist", "folder", "track"])]
    search: Option<String>,
    /// List tracks in this playlist's running order.
    #[arg(long, conflicts_with_all = ["folder", "track"])]
    playlist: Option<u32>,
    /// List a playlist folder by ID. Use 0 for the root.
    #[arg(long, conflicts_with = "track")]
    folder: Option<u32>,
    /// Fetch metadata, analysis and sample audio ranges for one track ID.
    #[arg(long)]
    track: Option<u32>,
}

// A label comes from a catalog and may include terminal control characters.
fn label(text: &str) -> String {
    unwrap_menu_label(text)
        .unwrap_or(text)
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

fn contained_file(root: &Path, relative: &str) -> Result<PathBuf, BoxedError> {
    if relative.is_empty()
        || relative.contains('\\')
        || !Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("Expected a file path relative to the export.".into());
    }
    let file = root.join(relative).canonicalize()?;
    if !file.starts_with(root) || !file.is_file() {
        return Err("Expected a regular file inside the export.".into());
    }
    Ok(file)
}

fn classic(root: &Path, track_id: Option<u32>) -> Result<(Medium, Vfs), BoxedError> {
    let root = root.canonicalize()?;
    if !root.join(Medium::PDB_PATH).try_exists()? {
        return Err(
            "Missing PIONEER/rekordbox/export.pdb. Choose a classic export. OneLibrary alone is unsupported.".into(),
        );
    }
    contained_file(&root, Medium::PDB_PATH)?;
    let medium = Medium::from_volume(&root, ServedSlot::USB)?;
    let mut vfs = Vfs::new();
    if let Some(id) = track_id {
        let track = medium
            .library()
            .tracks
            .get(&id)
            .ok_or("Unknown track ID.")?;
        let relative = track.file_path.trim_start_matches('/');
        let file = contained_file(&root, relative)?;
        vfs.mount_file(
            &format!("/{}/{relative}", ServedSlot::USB.vfs_prefix()),
            &file,
        )?;
    }
    Ok((medium, vfs))
}

/// Two seconds of quiet metronome clicks as mono, 16-bit PCM. This lets the
/// probe exercise the actual NFS range reads without shipping music or a PDB.
fn demo_wav(bpm: u32) -> Vec<u8> {
    const RATE: u32 = 44_100;
    const BYTES: u32 = RATE * 2 * 2;
    let mut data = b"RIFF".to_vec();
    data.extend((36 + BYTES).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(RATE.to_le_bytes());
    data.extend((RATE * 2).to_le_bytes());
    data.extend(2_u16.to_le_bytes());
    data.extend(16_u16.to_le_bytes());
    data.extend(b"data");
    data.extend(BYTES.to_le_bytes());
    for frame in 0..RATE * 2 {
        let phase = (frame * bpm % (RATE * 60)) / bpm;
        let sample: i16 = if phase < 220 {
            if phase % 44 < 22 { 2048 } else { -2048 }
        } else {
            0
        };
        data.extend(sample.to_le_bytes());
    }
    data
}

fn demo_medium(track_id: Option<u32>) -> Result<(Medium, Vfs), BoxedError> {
    let mut library = Library::default();
    let mut vfs = Vfs::new();
    for (id, title, bpm) in [
        (1, "First Light", 120),
        (2, "Night Bus", 128),
        (3, "Last Train", 140),
    ] {
        let data = demo_wav(bpm);
        let filename = format!("demo-{id}.wav");
        let file_path = format!("/Contents/{filename}");
        let track = Track {
            id,
            title: title.into(),
            artist: "Prolink Demo".into(),
            file_size: u32::try_from(data.len()).map_err(io::Error::other)?,
            file_path,
            filename,
            tempo: bpm * 100,
            sample_rate: 44_100,
            sample_depth: 16,
            duration: 2,
            container: Container::WAV,
            ..Track::default()
        };
        if track_id == Some(id) {
            vfs.add_file(
                &format!("/{}{}", ServedSlot::USB.vfs_prefix(), track.file_path),
                data,
            );
        }
        library.tracks.insert(id, track);
    }
    if track_id.is_some_and(|id| !library.tracks.contains_key(&id)) {
        return Err("Unknown demo track ID.".into());
    }
    library.playlists.insert(
        1,
        Playlist {
            id: 1,
            name: "Demo set".into(),
            track_ids: vec![2, 1, 3],
            ..Playlist::default()
        },
    );
    Ok((Medium::synthetic(ServedSlot::USB, library, "DEMO"), vfs))
}

async fn sample(
    vfs: Vfs,
    path: &str,
    expected: u64,
    report: &mut String,
) -> Result<(), BoxedError> {
    let server = NfsServer::start_loopback(Arc::new(RwLock::new(vfs)))?;
    let mut client = NfsClient::connect_loopback(server.ports().portmap).await?;
    let mounted = client.mount_slot(Slot::USB).await?;
    let sampled = async {
        let file = client.open(&mounted, path).await?;
        let size = file.size();
        if size != expected {
            return Err("The dbserver and NFS reported different audio file sizes.".into());
        }
        writeln!(report, "Audio size  {size} bytes")?;

        // The three windows coincide on very short tracks. Read each only once.
        let last = size.saturating_sub(SAMPLE);
        let mut positions = vec![0, last / 2, last];
        positions.dedup();
        for offset in positions {
            let bytes = client.read_range(&file, offset, SAMPLE).await?.len();
            if u64::try_from(bytes)? != SAMPLE.min(size - offset) {
                return Err("The server returned a short audio read.".into());
            }
            writeln!(report, "NFS read    {bytes} bytes at offset {offset}")?;
        }
        Ok::<_, BoxedError>(())
    }
    .await;
    let unmounted = client.unmount(&mounted).await;
    sampled?;
    unmounted?;
    Ok(())
}

async fn load(db: &mut DbClient, vfs: Vfs, id: u32, report: &mut String) -> Result<(), BoxedError> {
    let metadata = db.metadata(Slot::USB, id).await?;
    let info = db.track_info(Slot::USB, id).await?;
    if info.path.is_empty() || info.size == 0 {
        return Err("The server returned no readable audio path or size for this track.".into());
    }
    let cues = db.analysis(Slot::USB, id, Analysis::CuePoints).await?;
    let beats = db.analysis(Slot::USB, id, Analysis::BeatGrid).await?;
    writeln!(report, "Track {id}     {}", label(&metadata.title))?;
    writeln!(report, "Artist      {}", label(&metadata.artist))?;
    writeln!(report, "Cue data    {} bytes", cues.len())?;
    writeln!(report, "Beat grid   {} bytes", beats.len())?;
    sample(vfs, &info.path, info.size, report).await
}

async fn browse(db: &mut DbClient, args: &Args, report: &mut String) -> Result<(), BoxedError> {
    let items = if let Some(id) = args.playlist {
        db.playlist(Slot::USB, id, false, SortOrder::DEFAULT)
            .await?
    } else if let Some(id) = args.folder {
        db.playlist(Slot::USB, id, true, SortOrder::DEFAULT).await?
    } else if let Some(term) = &args.search {
        db.search(Slot::USB, term, SortOrder::DEFAULT)
            .await?
            .into_iter()
            .filter(|row| row.item_type.masked() == ItemType::TRACK_TITLE)
            .collect()
    } else {
        db.tracks(Slot::USB, SortOrder::DEFAULT).await?
    };
    let total = items.len();
    writeln!(report, "Showing {} of {total} entries", total.min(MAX_ROWS))?;
    for item in items.iter().take(MAX_ROWS) {
        let kind = match item.item_type.masked() {
            ItemType::FOLDER if args.folder.is_some() => "folder",
            ItemType::PLAYLIST if args.folder.is_some() => "playlist",
            _ => "track",
        };
        writeln!(report, "{kind}  {}  {}", item.id, label(&item.label1))?;
    }
    Ok(())
}

async fn probe(mut args: Args) -> Result<String, BoxedError> {
    let export = args.export.take();
    let (medium, vfs) = tokio::task::spawn_blocking(move || match (args.demo, export) {
        (true, None) => demo_medium(args.track),
        (false, Some(path)) => classic(&path, args.track),
        _ => Err("Choose either --demo or a classic export folder.".into()),
    })
    .await??;

    let server = DbServer::start(
        DbServerConfig {
            device: BrowsableDeviceNumber::new(4).ok_or("Invalid test server number")?,
            address: Ipv4Addr::LOCALHOST,
            interface: None,
            port: 0,
            query_port: Some(0),
        },
        [Arc::new(medium)],
    )
    .await?;
    let query_port = server
        .query_port()
        .ok_or("Test dbserver port query did not bind")?;
    let db_port =
        DbClient::query_port_at(Ipv4Addr::LOCALHOST, query_port, Duration::from_secs(3)).await?;
    if db_port != server.port() {
        return Err("Test dbserver returned an unexpected port.".into());
    }
    let mut db = DbClient::connect_at(
        Ipv4Addr::LOCALHOST,
        db_port,
        BrowsableDeviceNumber::new(2).ok_or("Invalid test client number")?,
        DbConfig::default(),
    )
    .await?;
    let source = if args.demo { "demo" } else { "classic export" };
    let menus = db.root_menu(Slot::USB).await?;
    let mut report = format!(
        "Test Deck on loopback ({source})\nRoot menus  {}\n",
        menus.len()
    );
    if let Some(id) = args.track {
        load(&mut db, vfs, id, &mut report).await?;
    } else {
        browse(&mut db, &args, &mut report).await?;
    }
    db.close().await?;
    Ok(report)
}

pub(super) async fn run(args: Args) -> Result<(), BoxedError> {
    let report = tokio::time::timeout(PROBE_TIMEOUT, probe(args))
        .await
        .map_err(|_| "Test Deck timed out after 25 seconds.")??;
    io::stdout().lock().write_all(report.as_bytes())?;
    Ok(())
}
