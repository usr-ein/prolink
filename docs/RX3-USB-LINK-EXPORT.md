# Experimental XDJ-RX3 USB Link Export

This is a computer source for one XDJ-RX3 connected by its rear USB-B port.
The RX3 browses a classic export and plays the files itself. The computer
does not send a framebuffer, mix live software decks or write to a database.

## Before starting

- Use one direct USB cable and a dedicated USB network adapter. Check the
  [XDJ-RX3 manual, pages 13 and 32](https://downloads.support.alphatheta.com/manuals/all-in-one-dj-systems/XDJ-RX3/XDJ-RX3_DRI1702C_manual.pdf#page=13)
  for the Link Export driver and wiring. An audio output alone is insufficient.
- Use `prolink interfaces` to identify the adapter. On Linux and macOS, choose an
  active wired adapter with a single IPv4 address in the 169.254.0.0/16 range.
  The command requires the adapter name and leaves host settings alone.
- Prepare a small disposable Device Library export containing
  `PIONEER/rekordbox/export.pdb`, its audio, analysis and artwork. Use only
  material you intend to share. Never select a home directory or a live music
  collection. Device names and IP addresses cannot authenticate a peer.
- Close other DJ software using the same ports. Keep the export unchanged
  while sharing. The network service reads the files directly.

## Companion project

[Recordbox](https://github.com/fantuz/recordbox) is a separate DJ library
and performance application. Its [RX3 integration](https://github.com/fantuz/recordbox/blob/65ced1f6115a8f146a145eee3a1169c85f170866/docs/PRO-DJ-LINK-LIBRARY.md#xdj-rx3-usb-link-export)
prepares a private snapshot and supplies the USB MIDI activation. In
**PRO DJ LINK**, select **Share a test export**, then **XDJ-RX3 USB Link
Export (experimental)**. Review the adapter and snapshot first. Recordbox
ships its own pinned helper. Its snapshot limits belong to that application.
The standalone CLI below requires a separate MIDI owner.

## Network helper

```sh
prolink --interface "$RX3_ADAPTER" link-export --usb "$CLASSIC_EXPORT" --stop-on-stdin-eof
```

The parent keeps a pipe open on stdin. A line containing exactly
`LINK_EXPORT_READY` means that the catalog was read and listeners bound.
The parent can now start refreshing the RX3 MIDI activation. The CLI alone
does not send MIDI. Readiness confirms local startup only. The experimental
USB identity reply retains the label `Recordbox` used by the companion.
The computer waits for an RX3 announcement before transmitting. It probes
computer numbers and uses 17 or 18. It never takes a player number or
becomes tempo master. A rejected join, missing RX3 for 45 seconds, or
eight seconds without another RX3 announcement ends the session.

The selected adapter carries UDP discovery and status on 50000 and 50002.
TCP 12523 returns the browse port. UDP 50111 returns mount and NFS ports.
NFS presents a virtual root containing listed audio files only. The PC mode
does not require the player-mode portmapper on UDP 111. The existing
`serve --usb` player role retains its original ports and wire format.

Stop playback first. Stop the activation and close the pipe or press Ctrl-C.
A clean stop revokes access and releases listeners before printing
`LINK_EXPORT_STOPPED`. Do not treat this as confirmation of a hardware eject.

## Qualification

1. Confirm the computer appears in SOURCE with one RX3 attached. Record OS,
   driver, adapter and firmware. Test a missing adapter and a disconnected cable.
2. Browse playlists and all tracks. Search for a title that is not first in
   alphabetical order. Check that the selected track loads on each deck.
3. Check actual playback, seeking past the first few seconds, artwork, beat
   grid, overview, detailed waveform, memory points and hot cues. Check stereo
   orientation and reconnect after stopping. Record unsupported responses.
4. Repeat the existing virtual-player tests separately. A successful loopback
   transfer tests the software only. Physical qualification is pending.

This first implementation uses classic DAT and EXT data. It does not serve
a live master.db, handle 2EX-only data or save edits made on the deck.
Reference material for interoperability includes the
[rbxport RX3 hardware notes](https://github.com/chrisle/rbxport/blob/cbca3116a7c9b08695f6bf2929f2bf0c6cd8cc2e/docs/reference/link-testing.md),
[computer packets](https://github.com/chrisle/rbxport/blob/cbca3116a7c9b08695f6bf2929f2bf0c6cd8cc2e/crates/rbl-prolink/src/lib.rs)
and [join sequence](https://github.com/chrisle/rbxport/blob/cbca3116a7c9b08695f6bf2929f2bf0c6cd8cc2e/crates/rbl-link/src/join.rs).
Those tests concern another implementation. No physical pass is claimed here.
