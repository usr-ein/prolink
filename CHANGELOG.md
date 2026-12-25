# Changelog

What changed between releases of the prolink crates, and above all what
changed **on the wire**. A real CDJ sees only the wire, so every change there
is listed under its own heading, with the capture that justifies it.

Releases before 0.4.0 are described by their tags (`v0.1.0` to `v0.3.0`) and
by [`work_log/`](work_log/README.md).

## Unreleased

What a TriMixxx deck served, and where, that it should not have (TriMixxx
1.0.2). No wire change: on the players' link everything is asked and
answered as before.

### Behind the API

- **prolink:** `local_volumes` offers a plain stick on Linux only where the
  kernel's mount table has a USB disk (`/dev/sd*`), the rule TriMixxx's own
  browser keeps. A deck's release card mounts its read-only root's two
  layers under `/media` (overlayroot's `root-ro` and `root-rw`), and every
  player on the link was offered the first as a stick called `root-ro`: the
  whole system, with the ALSA test sounds as its music, in the USB slot a
  real stick should have had. macOS keeps the mount-point rule.
- **prolink:** the dbserver takes connections only from its player's
  interface, as the player's NFS sockets already did:
  `DbServerConfig::interface`, which `VirtualPlayer` sets to the interface
  it announces on. Its two listeners, the dbserver and the port query on
  12523, were on every interface, so a deck's sticks could be browsed from
  its Wi-Fi network too. `DbServerConfig` is no longer `Copy`.
- **prolink-cxx:** a session opened on a named interface waits for it to
  have an address, as it waits for a network when it chooses, where it
  refused to open. A TriMixxx deck names its Ethernet port, which has none
  until a cable is plugged in, and is a player there and nowhere else: with
  no cable it was one on its Wi-Fi, the next best guess.

### Local tests and experimental USB Link Export

- `test-deck` browses a synthetic library or a trusted classic export over
  loopback. The regression suite checks complete beat grid replies for
  signed edits and cleared mirrors.
- `virtual-cdj` sends bounded idle announcements to a local rekordbox.
  The client now reads compact introduction and root menu replies alongside
  padded player replies. See [the local checks](docs/TESTING.md#same-computer-checks).
- `link-export` offers a classic library to one RX3 on a named USB Ethernet
  adapter. It uses a separate computer role and revokes database and audio
  access when the session stops. [Hardware checks](docs/RX3-USB-LINK-EXPORT.md)
  remain open.

## 0.5.0

Plain sticks both ways, and a medium's size ([work log 034](work_log/034-plain-sticks-both-ways.md)).
None of it has met a real CDJ yet. The first release tagged since v0.3.0:
0.4.0, below, was never tagged, and v0.5.0 carries it too.

### On the wire

- **A medium's size is eight bytes, and ours is the volume's own.** The media
  response carries total and free bytes as eight big-endian bytes at `0xb0`
  and `0xb8` (S13 f98: `00000007 28ca8000` and `00000005 439f8000`, 28.6 GiB
  with 21.1 free; S4b, S15a), and `0x4902` as two little-endian words each,
  the high one first. We read and wrote four bytes at `0xb4` and `0xbc`, and
  left the captured answer's high words in place, so every medium we served
  was announced as that captured 32 GB stick. `docs/PROTOCOL.md` §3.3.
- **Three requests are answered with nothing.** A player hands the server of
  a plain file the preview waveform (`0x2005`) and the seek table (`0x2205`)
  it worked out for it, and says which files it cannot play (`0x3503`); an
  emulated CDJ-2000NXS serving a plain stick answers none of them
  (`emu-captures/PLAIN-STICKS.md` §7.7, E14, E15). **`0x3503` comes about
  rekordbox tracks too**, so this reaches our rekordbox media: real NXSs sent
  it to this library's server about a 24-bit WAV (S11 f53269, S12 f26442,
  track type 1), and a real NXS serving a rekordbox stick answered it with
  nothing (S13 f32340). We acknowledged them, as any request we do not
  implement (S11 and S12: `0x4003`), and a player waiting for no reply takes
  one for the answer to its next request (F16).
- **A stick with no rekordbox library can be served, by its folders**, as a
  CDJ serves one (`emu-captures/PLAIN-STICKS.md` §10.1, read off emulated
  NXSs). It is described with its volume label, no date, no `1000`, no
  counts and `02 00` at `0xaa`, in the media response, and likewise in
  `0x4902` (inferred: no capture has one about a plain stick); its
  root menu is one category, FOLDER; `MENU_FOLDER` lists folders, then
  files; `GET_GENERIC_METADATA` answers a file's tags, read when a player
  first asks; `GET_TRACK_INFO` answers five items and no path; `0x3100`
  answers the file's place in its folder; the preview and the seek index
  are zeros; the artwork is the file's JPEG or its folder's `cover.jpg`,
  read when a player asks for it, the last 4 MiB of them and those of files
  a player has loaded kept (another TriMixxx deck asks about every file); and
  NFS opens the file by the name a player asks for, `?` then `D <folder>
  <entry>`. Until now such a stick was refused. An emulated NXS browses one,
  reads its tags, loads a file and plays it (E23). We list less than a CDJ
  does: only what a player can play (`docs/PROTOCOL.md` §8).
- **Our status can say a plain file is loaded**: track type `2` at `0x2a`,
  with the file's id on its medium, as a CDJ playing one says (`02 03 02 00`
  at `0x28`, `PLAIN-STICKS.md` §7.8); a player then names it with
  `GET_GENERIC_METADATA`. We said `1`, a rekordbox track, for anything
  loaded.
- **We ask about a player's plain files as a player does**: a file's tags
  with `GET_GENERIC_METADATA` and track type 2, never the `0x2002` a
  rekordbox track is asked with; its track info and artwork by its own id;
  and the file itself with one NFS `LOOKUP` of `?` then `D <folder> <entry>`
  on the export's root, the two numbers its track info gives
  (`PLAIN-STICKS.md` §4.4, §7.1-§7.3). An emulated NXS's plain stick is named
  and streamed this way (E24).
- **Each player is asked about its own media.** Covers, preview waveforms,
  and a plain stick's walk, tags and track info went over one dbserver
  connection, to whichever player was asked first, and a player asked about
  another's file answers for its own file of that id: a second player's
  covers and previews came from the first, and its plain stick was walked,
  named and opened as the first one's, which two emulated NXSs showed. One
  connection per player now, each player asked about its own (E24). And a
  connection held from before that fails, as one does once its player has
  restarted, is asked on again once, freshly opened: a player's plain stick
  put back after its player restarted was otherwise not walked at all.

### Behind the API

- **prolink-proto:** `MediaResponse::total_bytes` and `free_bytes` are `u64`,
  and `MediaResponseBuilder::size` takes `u64`; a size not given is sent as
  zero rather than as the template's. `MediaInfo`'s sizes are `u64`, its two
  "unknown" words (7 and 5 in the capture) being their high words.
- **prolink-proto:** `MediaResponse::is_plain` and
  `MediaResponseBuilder::plain`; `MediaInfo::plain`; `LoadedTrack::track_type`.
- **prolink-proto:** `MessageKind::HAND_BACK_WAVEFORM_PREVIEW`,
  `HAND_BACK_VBR_INDEX` and `UNPLAYABLE`. `MessageKind::expects_no_reply` is
  true for them, and for `UNKNOWN_3001`, which the server already left
  unanswered.
- **prolink:** `MediaDescription::total_bytes` and `free_bytes` are
  `Option<u64>`, and `MediaDescription::plain` says a stick is plain.
- **prolink:** `Medium::open` reads a mounted medium of either kind, and
  `Medium::from_folders` a plain one: `folders`, `is_plain`, `track_count`,
  `tags` and `track_files` say what it holds, and `cover_bytes` how much of
  its covers it keeps (`COVER_BUDGET`). `serve::folder` walks a stick as a
  player is shown it (`FolderTree`, `WalkLimits`) and `serve::tags` reads a
  file's tags (`FileTags`, no pictures) and, apart, its `cover`. `local_volumes` finds every mounted
  stick, `Volume::rekordbox` says which kind it is, and `volumes::label_of`
  is public. `Error::NoMusic` refuses a plain stick with nothing to play.
- **prolink:** `DbClient::generic_metadata`, `plain_track_info` and
  `plain_artwork`; `TrackInfo::plain_lookup`; `NfsClient::open_plain`.
- **prolink-cxx:** a session serves every stick mounted on its host, a plain
  one by its folders, where it served rekordbox ones only; a stick it cannot
  serve is looked at again 30 s later, or at once when another is mounted
  there. `MediaInfo::plain` says a player's slot holds a plain stick, and
  `fetch_plain_tree`, `fetch_plain_metadata`, `fetch_plain_artwork` and
  `fetch_plain_file_streaming` read one (`PlainEntry`, `take_plain_tree`,
  `take_metadata`). `set_loaded_track` takes `plain`, and `served_file_id`
  and `served_file_path` turn a file of a plain stick we serve into the id a
  player knows it by, and back.

### Rust 1.97 or later

The workspace's floor is the toolchain it is built with, where it was 1.88:
lofty 0.24 needs 1.89 whatever its manifest says, and Sam wants "the most
modern rust". CI's MSRV job now runs the version it names; it ran the pinned
toolchain all along. CI is green again, after a week red on formatting and
the pinned clippy.

### New dependencies

- **lofty 0.24** (MIT OR Apache-2.0), default features off: a plain file's
  tags, duration, bitrate and picture. Not 0.25: it does not build without
  its default feature, compressed ID3v2 frames, which brings flate2 and four
  crates more.
- **rustix 1** (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT), `fs`
  only: `statvfs`, for a served medium's size, where the workspace forbids
  `unsafe`.

## 0.4.0

What the CDJ-to-CDJ captures teach ([work log 033](work_log/033-what-the-cdj-to-cdj-captures-teach.md)).
None of it has met a real CDJ yet.

### On the wire

- **We give up keep-alive byte `0x25` to a real deck.** It says whether a
  device was first on the network, and exactly one device on a link says so:
  a deck saying it beside another that says it too re-claims its number every
  few seconds for as long as it hears it (S10-S24: 18-249 claims a session
  beside this library's ancestors; S24b and S18). We used to say it for good
  after starting into an empty network, which kept a CDJ re-claiming for ever
  beside us. Now another device's keep-alive saying `0x02`, or a `0x05`
  answering our own stage-3 claim (S13 17.391, S26 5.606), makes us say `0x01`
  for good, and a `0x05` ends our stage-3 burst there. No new packet type: we
  never send `0x05`. `docs/PROTOCOL.md` §2.5.
- **Status goes out at once when what we publish changes**: the master claim,
  the successor at `0x9f`, sync, play state, the loaded track, a slot's state.
  Never sooner than 62 ms after the last packet (S28's floor, 61.7 ms), and
  otherwise every 200 ms as before. Same packets, same contents; only when
  they leave. A real deck sends status the same way, and a hand-over waits for
  it: one asked for master named its successor 172 ms after its `0x27` here
  before, against 3.3-5.2 ms on S28's decks. `docs/PROTOCOL.md` §3.2, §3.3b.
- **We ask a peer about a slot as a deck does** (prolink-cxx): when its status
  shows the slot loaded, again every 5 s while unanswered, and never once
  answered, until the slot empties and loads again. A real deck asks 0.3-0.9 s
  after a slot turns loaded and retries every 5.03 s until answered (all eight
  answered deck-to-deck queries in the corpus; S10, S10b). We used to ask
  about both slots of every peer every 5 s, answered or not, loaded or not.
  `docs/PROTOCOL.md` §3.3.

### Behind the API

- **prolink-cxx:** taking and handing over tempo master wake on the monitor's
  events instead of a 100 ms poll, so we claim in the packet after a holder's
  `0x9f` names us, and let go in the packet after our successor claims. The
  deadlines stay: the `0x26` once more after 300 ms without a grant, nothing
  more after 2 s, and a successor that never picks up is still given up on.
- **prolink:** `PeerMedia` forgets a slot's description when the slot is empty
  (kept through the eject's unmounting states), so the next medium is
  described afresh; `VirtualCdj::ask_media` asks about one slot without waiting
  for the answer.
- **prolink-cxx:** a slot losing its description is a `MediaInfo` event, so a
  medium taken out of a player still reaches the host as an empty slot. It used
  to reach it as the zeroed answer about an empty slot, which only came because
  every slot was asked about every 5 s.
- **prolink-cxx:** `Player::is_playing`, the status flag `0x40`: what goes
  with beats and with taking master, where the play state does not (a deck
  playing a plain file is at play state 3 with the flag clear; emulated, E12).
- **prolink:** `VirtualCdj::offer_tempo_master` refuses while a hand-over is
  in flight, so a master names one successor at a time: a player claims
  12-69 ms after it is named (S28), and a second name written over the first
  could leave two of them claiming master. A hand-over asked for with a `0x26`
  still overrides an offer.
