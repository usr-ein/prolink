<!--
SPDX-License-Identifier: GPL-3.0-only

Originally written for the `prolinks-compat` research project by the same
author, and relicensed here under GPL-3.0-only. The evidence is the author's
own captures of the author's own hardware — two CDJ-2000NXS on firmware 1.44 —
and is not derived from any other project's documentation.
-->

# The Pro DJ Link protocol, as observed

**This is the specification `prolink` is implemented from.** It describes the
protocol as it actually behaves on CDJ-2000NXS hardware running firmware 1.44.

Every `F<n>`, `C<n>` and `O<n>` in this document and in the source is a citation
into the research record that established it: `F` a finding, `C` a correction to
the pre-hardware literature, `O` an observation. That record lives in the
`prolinks-compat` research project; the captures it was drawn from are in
[`captures/`](../captures/), and the claims it supports are reproduced here in
full, so this document stands alone.

Everything below is marked:

- **confirmed** — observed on the wire from real hardware, usually with our own
  implementation reproducing it byte-for-byte;
- **inferred** — consistent with observation but not directly demonstrated;
- **unknown** — we reproduce bytes we do not understand.

A note on how to read the "unknown" entries: several fields here are values we
copy without knowing their meaning. That is deliberate. The alternative —
sending a plausible zero — has broken playback twice (F33, F35).

---

## 1. Network model

| Port | Transport | Purpose |
|---|---|---|
| 50000 | UDP, broadcast | Discovery, device-number claiming, keep-alive |
| 50001 | UDP | Beat / sync (not implemented here) |
| 50002 | UDP, **unicast** | Status, media query, device settings |
| 12523 | TCP | "Which port is your dbserver on?" |
| 1051 | TCP | dbserver — the metadata protocol LINK drives |
| 111 | UDP | ONC RPC portmapper → mountd, nfsd |
| 2049 | UDP | nfsd (standard port) |
| 48276 | UDP | mountd (Pioneer's port; discover it via portmap anyway) |

Addressing is link-local (`169.254.0.0/16`), self-assigned. A CDJ tries DHCP
about three times first and takes ~9 s to send its first packet after power-on —
worth knowing when timing a capture (F8).

**A CDJ does not answer ICMP.** Ping is useless as a reachability test.

Every UDP packet begins with the 10-byte magic `Qspt1WmJOL`, then a one-byte
type. **The header differs by port**: on 50000 a subtype byte follows the type
and the name starts at `0x0c`; on 50002 the name starts at `0x0b` and byte
`0x1f` is a structural `0x01` (C14). Reusing one decoder for both yields
plausible nonsense rather than an error.

---

## 2. Discovery and device numbering — UDP 50000

### 2.1 Packet types *(confirmed)*

| Type | Name | Length | |
|---|---|---|---|
| `0x0a` | HELLO | `0x25` | "I am here" |
| `0x00` | CLAIM_MAC | `0x2c` | stage 1 |
| `0x02` | CLAIM_IP | `0x32` | stage 2 |
| `0x04` | CLAIM_NUMBER | `0x26` | stage 3 |
| `0x05` | NUMBER_IN_USE | `0x26` | "the number I hold is N" |
| `0x06` | KEEP_ALIVE | `0x36` | every 2.0 s |
| `0x08` | NUMBER_CONFLICT | `0x29` | "that number is mine" |

The subtype byte equals the total length for every type. `research/02` §0.1
gives type `0x04` a length of `0x2a`; it is `0x26` (C2).

### 2.2 The handshake *(confirmed)*

```
3× HELLO → 3× CLAIM_MAC → 3× CLAIM_IP → N× CLAIM_NUMBER → KEEP_ALIVE forever
```
~300 ms apart, all broadcast. **N is 3 when the device boots into an empty
network and 1 when it joins one that already has peers** (C13). It is *not*
governed by the auto/manual setting, as `research/02` §1.0 has it — three
controlled boots with the assignment mode held constant settle that.

### 2.3 Automatic vs manual numbering *(confirmed)*

Byte `0x31` of CLAIM_IP: **`0x01` automatic, `0x02` a specific number** (F36).
Every capture before F36 had both decks manually numbered, so only `0x02` had
ever been seen — `research/02` marked this "confirmed" on documentation alone.

An auto-numbered deck alone on an empty network **picked 2, not 1**, with 1
free. So auto assignment is not "lowest free number"; the deck's previous manual
setting was 2, which suggested it is remembered.

**AUTO is a remembered preference, not a negotiation** (F58). Both decks
cold-booted together, 200 ms apart, both on AUTO — `S26-initialization-both-auto`:

```
0.000  .202.84   hello ×3            0.200  .103.172  hello ×3
0.898  .202.84   claim_mac ×3        1.091  .103.172  claim_mac ×3
1.799  .202.84   claim_ip ×3  wants=2  mode=auto
1.993  .103.172  claim_ip ×3  wants=1  mode=auto
2.701  .202.84   claim_number ×3  wants=2
2.894  .103.172  claim_number ×3  wants=1
3.602  .202.84   keep_alive 2        3.795  .103.172  keep_alive 1
```

Each deck asked for a different number **in its very first CLAIM_IP** and neither
ever moved: no back-off, no re-try at another number, nothing exchanged that
could be called arbitration. Both were settled 3.6 s after the first packet. So
there is no contention protocol to implement for the simultaneous case — two
decks that both remembered the same number would presumably fight, but no
capture has ever produced that and this one shows the mechanism is memory.

Both also ran the **final stage three times**, although the second deck began
200 ms after the first. That is consistent with C13 rather than a counterexample:
what the rule turns on is peers already *keep-aliving*, and at 0.200 s the first
deck had sent nothing but hellos.

**Type `0x05` is not only a mixer packet.** `research/02` §1.7 files it under
mixer channel assignment. An auto-numbered deck sends it carrying **its own**
number — same 38-byte layout as CLAIM_NUMBER, differing only in the type byte —
and it is absent from every capture with two manually-numbered decks.

It is **not** a rejection of the claim it answers (F58). At 5.605 s in S26 the
deck holding 1 answered a stray second CLAIM_NUMBER round *for number 2* with
`0x05` carrying **1**. A rejection would have named 2. So it advertises what the
sender holds, and it is only evidence against a claim when the two numbers
happen to match.

What it does is settle byte `0x25` of the keep-alive (§2.4): it comes from the
deck saying `0x02`, and the deck it answers says `0x01` from then on.

### 2.4 Keep-alive fields *(confirmed)*

- **Interval 2.0026 s**, a tight hardware timer — not the 1.5 s `research/02`
  gives, which traces back to what reference *tools* chose (C12). The 10 s
  device timeout is therefore 5 missed keep-alives, not 6–7.
- **Byte `0x25` is "was I first on this network?"** — `0x02` if the device was
  first, `0x01` if peers were already present. Not a CDJ/mixer role byte as
  documented, and not the peer count. A deck holding `0x02` keeps it as peers
  join (F9), but it is **not latched**: it is a role the decks settle, below.
- **Byte `0x35` is `00`** on nexus hardware, not `01` (C3). `0x64` is required
  for CDJ-3000 coexistence.
- Byte `0x30` of CLAIM_IP is a **CDJ/mixer role**, not a constant: a
  DJM-2000nexus sends `02`, a CDJ `01` (C1).
- The device name is 20 bytes, NUL-padded, and `CDJ-2000nexus` is the exact
  casing (F1).

### 2.5 Who was first is settled, and a deck that is not answered re-claims *(confirmed)*

Exactly one device on a link says `0x25` = `0x02`. Times below are seconds from
the capture's first Pro DJ Link packet.

- **An AUTO deck holding it answers a claim with `0x05`.** S13 17.389-17.392:
  player 1 (MANUAL) joins; player 2 (AUTO, `0x02`) answers player 1's first
  stage-3 claim with a unicast `0x05` carrying 2, 2 ms later; player 1 sends no
  more claims and says `0x01`. S26 3.602-5.606: both AUTO decks booted together
  and both say `0x02`; at its next keep-alive slot player 2 re-claims, player 1
  answers with `0x05` 1 ms later, and player 2 says `0x01` from then on.
- **MANUAL decks send no `0x05`.** In S02 and S2c the joiner hears the other's
  keep-alive and says `0x01` with nothing exchanged.
- **A deck saying `0x02` that hears another say it re-claims its number**, stage
  3 again, every few seconds, for as long as it hears the other. All twenty
  sessions S10-S24 have this library's ancestors on the link saying `0x02`
  beside a real deck that also says it, and the deck sends 18-249 claims a
  session (0.5-0.9 a second), its keep-alives up to 2.6 s apart. S24b: claims at
  3.283 and 8.189 while the Mac says `0x02`; silent from 4.799, the Mac is
  dropped and the deck says `0x01` (12.795), re-claims once, unanswered
  (14.998), says `0x02` (15.899), and claims nothing for 24 s; the Mac comes
  back saying `0x02` (39.576) and the claims start again (42.033). S18 the
  same: no claims while the Mac is silent (5.0-17.0). Saying `0x01` since it
  dropped the Mac (14.719), the deck re-claims once at 17.223, as S24b's did,
  and says `0x02` (18.124); beside the Mac saying `0x02` again, the claims
  resume at 21.428.
- **An unanswered re-claim takes the role.** When the holder leaves, the
  survivor re-claims once, unanswered, and says `0x02` (S24b 14.998-15.899;
  emulated, E07 23.611), and then answers the next joiner with `0x05` (E07
  56.165).
- **Not shown:** whether a deck saying `0x01` defends its own number against an
  AUTO joiner's proposal. Every `0x05` and every `0x03` in the captures came
  from the device saying `0x02`.

A device that says `0x02` beside a real deck and never answers is what makes
that deck re-claim for ever. This library announces as MANUAL and never sends
`0x05`, so it **steps aside**: another device's keep-alive saying `0x02`, or a
`0x05` answering its own stage-3 claim (which ends the burst there), makes it
say `0x01` for good. The role, and whatever a deck does with it, stays with a
real deck.

---

## 3. Status, media and settings — UDP 50002

### 3.1 Status is unicast to announced peers only *(confirmed)*

This decides the whole consume-side design. Every one of 1507 status packets in
one session went deck-to-deck; **not one reached a host that had not announced
itself**, though it was on the network with an address the whole time (F21).

| Mode | Media state | dbserver | Risk |
|---|---|---|---|
| Passive (no announcement) | poll MOUNT `EXPORT` | unavailable | none |
| Announced (virtual CDJ) | pushed, ~200 ms | available if number ≤ 4 | contends for a number |

**A number in 1–4 is required to be *browsable*, not merely preferred** (F45).
At device 5 a deck accepts the announcement completely — it puts us in its
device table and unicasts 900+ status packets to us — and then never sends a
single media query, so it never offers us as a source. The check precedes the
whole browse path, and the failure is silent. Serving is impossible when 1–4
are all taken; degrade to the observer number 7 with serving off.

### 3.2 CDJ status, type `0x0a` *(confirmed)*

284 bytes on firmware 1.44. **Length does not identify the generation** —
`research/03` maps `0x11c` to "Nexus 2", and a plain CDJ-2000nexus sends it
(F22). Sent every ~200 ms, **and at once when something changes**: about half
of S28's status packets come early, most carrying a changed field, and one
follows each beat packet by 3-13 ms. Never closer together than 61.7 ms to the
same peer (S28, 4,834 packets); the early ones cluster at ~64 ms. This library
sends one at once when the master claim, the successor at `0x9f`, sync, play
state, the loaded track or a slot's state changes, never sooner than 62 ms
after the last, and otherwise every 200 ms.

Media presence lives at offset `0x6f` (USB) and `0x73` (SD), and **nowhere
else** (F20). A device that does not emit status is a device with empty slots
however loudly it announces.

Across 749 consecutive packets from an idle deck only **six** bytes ever
changed. So our emitter starts from a captured skeleton and substitutes only
understood fields; the ~270 unknown bytes are reproduced exactly. That is the
difference between plausible and indistinguishable (F23).

*Observed but not imitated:* a real deck sends each status packet from a
different, incrementing source port (6688, 6689, …).

### 3.2b Ejecting is a sequence, and `0x03` is the signal *(confirmed)*

The slot bytes take four values, not two:

| Value | Meaning |
|---|---|
| `0x00` | a medium is present and mounted |
| `0x02` | unmounting |
| `0x03` | unmounting, second state |
| `0x04` | the slot is empty |

An eject walks all four, and the interesting part is what a **consumer** does
about it. Two captures, one with a deck actively holding a mount and one
without:

```
S15b, USB, deck B reading from deck A     S4b, USB, nobody mounted
t=68.171  0x00 → 0x02                     t=50.055  0x00 → 0x02
t=69.677  0x02 → 0x03                     t=51.569  0x02 → 0x03   (1.514 s later)
t=69.693  deck B sends UMNT '/C/'         t=51.633  0x03 → 0x04   (64 ms later)
t=69.877  0x03 → 0x04
```

Three things follow. The `0x02` dwell is **1.51 s in both**, so it is a fixed
delay and not the cost of some piece of work. The `UMNT` follows `0x03` by 9 ms
(SD) and 16 ms (USB) and never follows `0x02`, so **`0x03` is the state a
consumer acts on** — a server that goes straight from `0x00` to `0x04` skips the
only signal the deck responds to and leaves it holding a filehandle into a
medium that is gone. And the whole thing costs under two seconds.

This is what C9's "real players do call `UMNT`" is triggered *by*, and it is why
stopping a server is a sequence rather than closing sockets: see §6.

### 3.2c `0x46`–`0x47` is the sender's browse list size *(confirmed)*

The largest block of the status packet we send differently from a real deck,
and the answer is that we are right to.

Only one field in `0x40`–`0x60` ever moves: a 16-bit value at `0x46`. It is
zero in 30,905 of 46,012 captured packets and, where it is not, it is **an item
count that same deck had been given by a dbserver menu reply** — 651 while it
browsed a whole track list, 40 on the format stick, 15 and then 13 as it opened
two albums, 1 for a one-item list (F57). Seven of the eight values that can be
checked against the same capture's dbserver traffic match exactly; the eighth
is a count carried over from a medium browsed in a previous session.

So it is the sending player's **own screen**, not a statement about its media.
This library sends zero because it serves and browses nothing, which is what a
player with nothing on screen sends.

*Not* the key-matching indicator, which is what it was decoded looking for.

### 3.3 Media query `0x05` / response `0x06` *(confirmed)*

**The step no reference implementation performs, because none of them serve.** A
deck asks what a slot actually contains, and will not offer a medium it believes
is empty — announcing and emitting status are not enough (F24).

Query carries the requester, its IP, the target device and the slot. Response
(192 bytes):

| Offset | Field |
|---|---|
| `0x24` | device number |
| `0x28` | slot |
| `0x2c`–`0x6b` | media name, UTF-16 **big**-endian, 64 bytes |
| `0x6c`… | creation date, e.g. `2025-06-24` |
| `0x84`… | text: `1000` on every rekordbox medium, empty on a plain one; meaning unknown |
| `0xa4` | **track count** |
| `0xaa`–`0xab` | `01 01` on every rekordbox medium in the corpus; `02 00` on a stick with no rekordbox library |
| `0xac` | **playlist count** |
| `0xb0` / `0xb8` | total / free bytes, **eight bytes each** |

**The sizes are eight bytes wide.** Every medium in the corpus is larger than
4 GiB and has a non-zero high word: S13 f98's stick is `00000007 28ca8000`
bytes (28.6 GiB) with `00000005 439f8000` free (21.1 GiB), S4b's two sticks
are the same size, and S15a's SD card is `00000003 b9f14000` (14.9 GiB of a
16 GB card). This table had them as four bytes at `0xb4` and `0xbc`, which read
S13's medium as 0.68 GB with 1.13 GB free. This library built its answer on a
captured one and, before 0.5, announced every medium it served as that
captured stick, 28.6 GiB with 21.9 free; a size it was given went into the low
words only, under that stick's high words. Since 0.5 it says the volume's own
size. The dbserver's `0x4902` carries the same two sizes as two little-endian
words, the high one first (`prolink-proto`'s `MediaInfo`).

**When a deck asks.** One query per slot, 0.3-0.9 s after the peer's status
shows that slot loaded, or a few seconds after first hearing a peer that has
one (S26: 2.9 s), and not repeated once answered: all eight answered
deck-to-deck queries in the corpus (S13, S15a, S15b, S16a, S25, S26, S4b twice).
Never one for an empty slot. **Unanswered, it asks again every 5.03 s:** S10,
22 times while nothing answered; S10b at 4.29, 9.32 and 14.35 s, answered at
the fourth (20.44) and never asked again. This library asks the same way, on a
slot turning loaded, every 5 s while unanswered (F37 is the "once"). It used to
ask about both slots of every peer every 5 s, answered or not, loaded or not.

Answer with the true counts: a deck told there are no tracks has no reason to
offer the medium. **Except a stick with no rekordbox library**, which a CDJ
describes with its volume label, no date, no `1000`, no tracks, no playlists and
`02 00` at `0xaa`, and which another deck offers all the same, browsed with
track type 2 from its first request (`emu-captures/PLAIN-STICKS.md` §3, §10.1).
This library describes its own plain media that way, and an emulated NXS browses
them so (emu-capture E23). Its `0x4902` about a plain medium likewise has
`00 00 02 00` at `0x7c` and no `1000`; that is **inferred** from the UDP reply,
since no capture has a `0x3903` about a plain stick.

### 3.3b Sync and tempo master *(confirmed)*

Four fields of the status packet, plus two packets on 50001, describe the whole
of beat sync. Established from `S28-master-beat-sync-taglist`, the one session
in this corpus where the two decks were bridged so their **unicast** traffic was
captured (F48) — without that tap the handoff is invisible.

| Offset | Field |
|---|---|
| `0x89` | flags: `0x40` playing, `0x20` master, `0x10` sync, `0x08` on-air |
| `0x8c` | pitch, as a multiplier — same fixed point as the beat packet |
| `0x92` | track tempo ×100, or `0xffff` for "no track" (F49) |
| `0x9e` | `1` master, `2` master without a usable beat grid, `0` not master |
| `0x9f` | device being handed master, or `0xff` |

Only three bits of `0x89` ever move: across 46,012 captured status packets
exactly eight values appear, so `0x80` and `0x04` are always set and `0x08`,
`0x02`, `0x01` never are (F50). On-air is never set because no DJM took part in
any capture — a CDJ believes it is on air only because a mixer said so.

**A synced follower does not hold its own tempo.** When `0x10` lights, the deck
slews `0x8c` continuously so that `bpm × pitch` equals the master's `bpm ×
pitch` — measured to the last digit while the master's fader swept from 0% to
−4.7%: master `145.00 × 0.95300 = 138.19`, follower `143.00 × 0.96633 = 138.19`
(F51). So `0x8c` is the DJ's fader position only while sync is off.

The handoff, when a DJ presses MASTER on the other deck:

```
50001  0x26  40B unicast → master     body: requesting device number
50001  0x27  44B unicast → requester  body: answering device number, then 1
50002        old master:  0x9e=1, 0x9f=<successor>     ← both claim master
50002        new master:  0x9e=1, 0x9f=0xff
50002        old master:  0x9e=0, 0x9f=0xff
```

Those three status packets spanned 81 ms in the observed handoffs, and the two
that matter are 14 ms apart. **For that window two devices report themselves
master**, so a listener that treats `0x9e` as exclusive sees mastership flicker
— and whether it sees a spurious "nobody is master" depends on which packet it
processes first. Byte `0x9f` is what disambiguates (F52).

**The requester takes master on `0x9f`,** not on the `0x27`: in all five S28
handoffs the holder's `0x27` and the status naming its successor left within
1 ms of each other, and the requester's claim followed 16-73 ms after its
request; the holder let go 67-133 ms after it. A holder that names its
successor only on its next 200 ms status tick makes the whole handoff wait for
that tick (an emulated NXS asking this library's deck before 0.4: successor
named 172 ms after the `0x27`, the handoff complete at 373 ms).

The five handoffs in the corpus were all granted; a refusal has never been
observed, so the second body word of `0x27` is `1` in every example. `0x2a`
(sync control) has never been seen at all: SYNC is toggled on a deck's own
front panel, not over the network.

### 3.4 Device settings `0x35` / `0x36` *(confirmed)*

"LOAD SETTINGS from that device's medium" — and **it is not a file read** (F38).
The requesting deck mounts the NFS export, reads nothing from it, and asks here
instead. A server implementing only NFS sees a mount, concludes nothing was
wanted, and never learns a request was made.

```
0x35  40B unicast   0x24 requester, 0x25 slot
0x36  80B unicast   same, then 0x28 magic 0x12345678, one word, 32 settings bytes
```

The bytes come from `PIONEER/MYSETTING.DAT` — see §7.3.

---

## 4. File access — ONC RPC / NFSv2 over UDP

### 4.1 A CDJ-2000NXS serves NFS *(confirmed)*

The go/no-go gate for the whole transport, and it passes (F10):

```
100003  2  udp   2049  nfs
100005  1  udp  48276  mountd
100000  2  udp    111  portmapper
```

Three independent observations across three devices give the same numbers (F6),
so 48276 looks like a Pioneer constant rather than a per-boot allocation — but
portmap discovery is still the right way to find it.

### 4.2 Passive access works *(confirmed)*

A CDJ serves files to a host that has **never announced itself** (F11). The
mechanism: the export's access list is the whole link-local subnet
(`169.254.0.0/255.255.0.0`), so an unannounced host is inside the permitted set
by default (F12).

> **Caveat.** A device in dysentery's capture exported to two **per-host**
> entries instead. A device scoping its export that way would presumably refuse
> an unannounced client, making passive access firmware- or model-dependent. So
> treat `NFSERR_ACCES` on MNT as "try announcing first", not as fatal.

### 4.3 Exports *(confirmed)*

| Slot | Export |
|---|---|
| SD | `/B/` |
| USB | `/C/` |
| rekordbox collection | `/` |

Both confirmed on hardware — USB in F12, SD in F37. But `/C/EXPORT` has also
been seen for USB on other hardware, so **match on the prefix** rather than the
whole string (C6).

**A real deck never calls `EXPORT`.** Not once in any session: it goes straight
to `MNT` with the documented path (F37). Enumerating is still the more robust
*client* behaviour, but a server answering only `MNT` satisfies real hardware.

Real players *do* call `UMNT`, once per slot, following the physical eject
(C9, F37) — `research/06` lists it as unused.

**Pioneer's UTF-16LE convention is not applied uniformly within one structure.**
In an `EXPORT` reply the path is UTF-16LE and the group names are plain ASCII
(C7). Decoding the groups as UTF-16LE turns `169.254.244.181/255.255.255.255`
into CJK mojibake — this was flagged in our code as an explicit assumption
*before* the capture, and the capture falsified it.

### 4.4 Credentials *(confirmed)*

`AUTH_UNIX` with `machine_name=""`, `uid=0`, `gid=0`, no gids. The stamp is a
**per-call nonce**, not the magic constant `research/06` describes: every call
in the reference capture carries a different one (C8).

### 4.5 Filehandles: a CDJ breaks the spec *(confirmed)*

RFC 1094 says a filehandle is 32 **opaque** bytes echoed back verbatim. A
CDJ-2000NXS keeps only the leading **12** and overwrites the rest with its own
file reference (F28):

```
served:   8a5edab282632443219e051e 4ade2d1d5bbc671c781051bf1437897cbdfea0f1
returned: 8a5edab282632443219e051e 03012d0000001b58000000000303010000000162
          |____ first 12 kept ____| |______ replaced by the player _______|
```

A server that trusts the spec works perfectly for browsing and fails at exactly
the moment a DJ loads a track. **Key the handle table on the first 12 bytes.**

*Consequence for multi-slot serving:* a handle is normally a hash of the path,
so two media sharing a root mint identical handles for the same relative path —
the root most obviously — and after truncation nothing distinguishes them. Put
each medium in its own subtree.

### 4.6 Reads *(confirmed)*

Audio travels over NFS, **streamed rather than downloaded** (F18): a deck reads
progressively and seeks on demand, touching ~38% of a file during load plus 30 s
of playback plus cue juggling.

Real CDJs use **8192-byte** reads, the NFSv2 maximum, relying on IP
fragmentation (F19). Our client defaults to 1280 to stay under the MTU — safe,
measured at 1459 KiB/s, but 6.4× more round trips than the hardware uses.

Serving must answer **random-access reads with low latency during playback**; a
stall is an audio dropout on someone's deck. Measured working: 75 MB lossless
files read across their whole length, scrubbed without delay (F39).

### 4.7 Name matching *(confirmed)*

A rekordbox medium is **FAT32** — case-insensitive — and `export.pdb` does not
necessarily record a directory entry's case: the database says `Gesaffelstein`
where the directory is `GESAFFELSTEIN`. The pdb also stores **NFC** where the
filesystem reports **NFD** (`カガミ`), because rekordbox wrote them through
different APIs.

A server comparing bytes answers `NFSERR_NOENT` for files that are plainly
there. Match exactly first, then fall back to `NFC(name).casefold()`, and always
return the handle for the name **as stored** (O6).

**A plain file is opened by a name no directory lists** *(emulated)*. A
player loading a file off a stick with no rekordbox library walks no path: it
makes one `LOOKUP` on the export's root of `?` in UTF-16LE (`3f 00`) followed
by `D <folder> <entry>` in ASCII, upper-case hex, the two numbers being the
arguments 0 of the container and duration items of the file's track info
(`PLAIN-STICKS.md` §7.3; E12 f712 `3f 00 44 20 32 20 35`). The name is no valid
UTF-16, so it is matched on its bytes. Our server gives each plain file such a
name, from its folder's id and its own.

---

## 5. dbserver — TCP 1051

What the LINK button actually drives. Port discovery on 12523: a fixed 19-byte
query, a 2-byte reply. Both directions then exchange a 5-byte preamble
(`11 00 00 00 01`) before any message.

### 5.1 Wire format *(confirmed)*

Three things are easy to get wrong, and 208 real messages round-trip
byte-exactly once they are right (F7):

- **Two independent type numberings.** Every value is a tagged field
  (`0f`/`10`/`11`/`14`/`26`) and the header *also* carries a 12-byte blob of
  *argument* tags (`02`/`03`/`06`) describing the same arguments with different
  numbers. Both must agree.
- **Strings count characters, not bytes** — the length is the UTF-16 character
  count *including a trailing NUL*, so the bytes are twice that. The text is
  UTF-16 **big**-endian, the opposite of the NFS layer.
- **A zero-length binary argument is omitted entirely.** Not sent as an empty
  blob: absent. Reading one blindly desynchronises the stream.

Transaction ids start around `0x03800001`, not at 1 (C10).

### 5.2 Session shape *(confirmed)*

```
INTRODUCE → SUCCESS[0, our device number]
0x3e03    → 0x4b02[0x3e03, 0, our number, ""]     only from a foreign device
MENU_*    → SUCCESS[type, item count]
RENDER    → MENU_HEADER, n× MENU_ITEM, MENU_FOOTER
```

Three request types appear in ordinary browsing that `research/04` does not
document at all (C11): `0x3e03`, `0x3100` and `0x3d03`. All three must be
answered.

**Erroring on an unknown request is not free.** `0x3e03` answered with `0x4003`
made a deck fetch the root menu and then disconnect without opening anything
(F25). Two other undocumented requests must also be acknowledged: `0x3100` with
a bare `SUCCESS`, and `0x3d03` likewise *(the latter inferred — no capture shows
a real reply)*.

`0x0001` (MENU_CLOSE) draws **no reply at all** and must not discard state: a
deck sends it while still scrolling the list it is supposedly finished with
(F16, F27).

### 5.3 Concurrent menus *(confirmed)*

A deck does not browse one menu at a time. It dips into a metadata menu and
resumes a 692-item list at the next offset **without re-issuing the menu
request**, so a server must hold several result sets at once.

**Key them on `(descriptor, item count)`.** The count alone is not enough: F27
used it because the two menus in that capture had different sizes, and it broke
the moment metadata became 13 items and collided with a 13-track album (F41).
The descriptor's menu-target byte separates the list being scrolled (`M=1`) from
the transient menu dipped into (`M=2`), and it appears in both the menu request
and the render.

### 5.4 The descriptor *(confirmed)*

Argument 0 of nearly every request: `D << 24 | M << 16 | Sr << 8 | Tr`.

- **D** requesting device number
- **M** menu target (1 main / 2 transient)
- **Sr** slot: **SD 2, USB 3** (F37) — the discriminator when one connection
  carries two media
- **Tr** track type: 1 rekordbox, 2 unanalysed files

### 5.5 Root menu *(confirmed — all twelve)*

| id | type | | id | type | |
|---|---|---|---|---|---|
| `01` | `80` | GENRE | `11` | `90` | FOLDER |
| `02` | `81` | ARTIST | `12` | `91` | SEARCH |
| `03` | `82` | ALBUM | `14` | `93` | BITRATE |
| `04` | `83` | TRACK | `16` | `95` | HISTORY |
| `05` | `84` | PLAYLIST | `1b` | `8c` | **DATE ADDED** |
| `0a` | `89` | LABEL | `0c` | `8b` | KEY |

Labels are wrapped in **U+FFFA … U+FFFB** — presumably "this is a known
category, substitute your localised string". A bare label renders correctly and
is *not treated as openable* (F26). Flags are 0 on category items.

**Do not derive the id.** F26 computed it from the menu *request* type's low
byte and gave KEY the id BITRATE uses, so a deck opening KEY asked for bitrates.
F40 replaced that with `item type − 0x7f`, right for eleven of twelve and wrong
for DATE ADDED (`0x1b`/`0x8c`, a difference of `0x71`). Two derivations, two
exceptions — list them (F43).

### 5.6 Drilling in is a grid *(confirmed)*

One systematic request type: **`0x1000 | depth << 8 | category`**, where
*category* is the **menu request** type's low byte. All thirteen types seen in
one session are generated by that formula (F42):

```
0x1101 0x1102 0x1103 0x110a 0x1111 0x1112 0x1114   depth 1
0x1201 0x1202        0x120a               0x1214   depth 2
0x1301               0x130a                        depth 3
```

`research/04`'s three named messages — ARTISTS_FOR_GENRE, ALBUMS_FOR_ARTIST,
TRACKS_FOR_ALBUM — are three points in that grid.

> **Two numbering schemes coexist and disagree.** The category byte here is the
> *request* numbering (KEY `0x14`); the root-item id is a different numbering
> (KEY `0x0c`). This is exactly how F40's bug happened.

Arguments are `[descriptor, sort, filter…]` — one filter id per level. Chains
differ per category: GENRE narrows to an artist, then an album, then tracks;
ARTIST skips straight to albums; ALBUM straight to tracks.

**`ALL` entries** head a filtered list — id `0xffffffff`, type `0xa0`, label
`ALL` wrapped like a category — **but only when there is more than one entry**.
Choosing it sends `0xffffffff` as that level's filter, meaning "do not narrow".

**KEY has an extra level: harmonic tolerance** (F44). Choosing a key does not
list its tracks; it offers three widening matches, all with the same key id,
differing only in argument 0:

```
arg0=0   'Abm'                  1A
arg0=1   'Abm, B'               1A + 1B  (relative)
arg0=2   'Abm, B, Dbm, Ebm'     + the adjacent wheel positions
```

`0x1214` then takes `(key id, tolerance)` and returns tracks.

### 5.7 Sorting *(confirmed)*

The sort id is **argument 1** of `MENU_TRACK`, `MENU_PLAYLIST`, the drill types
and `MENU_SEARCH`. `0x1400` asks for the available orders; argument 2 names the
menu, and the reply is the same twelve regardless:

| id | type | | id | type | |
|---|---|---|---|---|---|
| 0 | `a1` | DEFAULT | 6 | `80` | GENRE |
| 1 | `a2` | ALPHABET | `0a` | `89` | LABEL |
| 2 | `81` | ARTIST | `0c` | `8b` | KEY |
| 3 | `82` | ALBUM | `0d` | `93` | BITRATE |
| 4 | `85` | BPM | `10` | `97` | DJ PLAY COUNT |
| 5 | `86` | RATING | `11` | `8c` | DATE ADDED |

**The sort selects the item's second column** — the feature that makes it
useful. The item type is **`(column field type << 8) | 0x04`**, so the familiar
`0x0704` is not "title and artist" as `research/04` names it, but *a track whose
second column is the ARTIST field*:

| sort | item type | label 2 | argument 0 |
|---|---|---|---|
| DEFAULT / ALPHABET / ARTIST | `0704` | artist | artist id |
| ALBUM | `0204` | album | album id |
| BPM | `0d04` | *(empty)* | `0x3390` = 132.00 |
| RATING | `0a04` | *(empty)* | rating |
| GENRE | `0604` | genre | genre id |
| LABEL | `0e04` | label | label id |
| KEY | `0f04` | `6A` | key id |
| BITRATE | `1004` | *(empty)* | `0x140` = 320 |
| DJ PLAY COUNT | `2a04` | *(empty)* | play count |
| DATE ADDED | `2e04` | `2025-11-13` | track id |

Numeric columns send an **empty** label and put the raw number in **argument
0** — the same slot that carries the file size in a track-info path item. The
deck formats it.

`DEFAULT` inside a playlist must keep the curated order.

### 5.8 Search *(confirmed)*

`[descriptor, sort, byte length, text, 0]`. Argument 2 is the term's UTF-16 size
*including its NUL*; **argument 3 is the text** (F44). A deck searches as you
type — one request per keystroke.

### 5.9 Metadata: thirteen items *(confirmed)*

`GET_METADATA` answers with **13** (F32), in this order: title, artist, album,
duration, tempo, comment, key, rating, colour, genre, date added, bitrate,
label.

- Each item carries the id of the **row it references** — artist 122, album 86 —
  not the track's own. That is what lets a player offer "more by this artist".
  Putting the track id everywhere renders identically and means something else.
- The **title item carries the artwork id**; without it a player never requests
  the image, so INFO shows no cover.
- Items are emitted unconditionally, including empty ones.
- Argument 0 is `1` on eight of them and `0` on the rest; the split matches no
  rule we can name and is reproduced as observed *(unknown)*.

### 5.10 Track info: six items *(confirmed)*

`GET_TRACK_INFO` answers with **6**, and returning only the path is enough to
render a track and walk it over NFS but **not enough to load it**:

| # | type | value |
|---|---|---|
| 1 | `04` | the **container** — `FileType` from pdb `0x5a` |
| 2 | `0b` | duration |
| 3 | `0d` | tempo ×100 |
| 4 | `23` | comment |
| 5 | `00` | path — **argument 0 is the file size** |
| 6 | `2f` | constant `1` *(unknown)* |

Two traps here, and we fell into both. **Argument 0 of the path item is the file
size** — zero on every other menu item ever captured, so it reads as structural
padding, and it is the one thing a load needs that browsing does not (F31).
And **the same type byte means different things in different replies**: `0x04`
is the title in `GET_METADATA` and the container here (F35).

### 5.11 Analysis data is **transformed**, not forwarded *(confirmed)*

A server cannot hand a player the bytes rekordbox wrote. Every blob is
converted: the file is big-endian, the wire little-endian, and three of five
change layout too (F30).

Every binary reply shares one envelope:

```
[request type, 0, byte length, blob, *trailing]
```

Argument 0 echoes the **request's message type**, not the track id.

| Request | Reply | Wire form |
|---|---|---|
| `0x2504` VBR index | `0x4502` | `PVBR` payload, every 32-bit word byte-swapped |
| `GET_BEAT_GRID` | `0x4602` | 20-byte LE prefix, then 16-byte entries: the file's 8-byte `(beat, tempo, time)` byte-swapped, padded with eight `0xff` |
| `GET_WAVEFORM_PREVIEW` | `0x4402` | each packed `PWAV` byte split into `(height = b & 0x1f, whiteness = b >> 5)`, then the 100-byte `PWV2` appended — 900 bytes, not 800 |
| `GET_WAVEFORM_DETAIL` | `0x4a02` | 20-byte LE prefix, then `PWV3` payload verbatim |
| `GET_CUE_POINTS` | `0x4702` | two blobs: 36-byte records `[order, hot cue, 0, 0, frame]` and `(time, loop_time)` pairs, **sorted by time** |

**`0x2504` is the MP3 VBR seek index and gates playback.** Without a
time-to-byte-offset table a player cannot seek, so it never issues a single
READ — a load that resolves the path perfectly and then does nothing.

Cue positions travel as a **frame index at 150 fps**, truncated not rounded
(271 ms → 40).

`GET_WAVEFORM_PREVIEW` carries the track id at **argument 2**, not 1 like its
siblings.

**The one field we cannot derive** *(unknown)*: the fifth prefix word of the
beat grid and detail waveform. The two observed values are for the same track in
the same load, so it is per-reply, monotonic, ~40,000/second — a counter or
allocator address. **It must be non-zero**: with zero the main waveform does not
draw (F33). We emit a counter of the same shape.

### 5.12 A plain medium: FOLDER, and three requests nobody answers *(emulated)*

A stick with no rekordbox library is served by its folders, and everything a
player asks of one is in `emu-captures/PLAIN-STICKS.md`, read off Pioneer's own
firmware on emulated NXSs; §10.1 there is the list a server must answer. In
short: `MENU_ROOT` answers one category, FOLDER (`0x11`, type `0x0090`);
`MENU_FOLDER 0x2006 [descriptor, sort, folder, files only]` lists folders
(`0x0001`) then files (`0x0004`, flags `0x02000000`, artwork id = the file's
id), the root being `0xffffffff`, and with the menu targets 3 and 4 of a load
the rows carry their ids and nothing else; `GET_GENERIC_METADATA 0x2202`
answers ten items from the file's tags; `0x3100` answers the file's place among
its folder's files; `GET_TRACK_INFO` answers five items with no path, the
container's and the duration's arguments 0 being the two numbers a player opens
the file by over NFS (§4.7); the analysis requests answer zeros or nothing.

**Three requests are answered with nothing at all**, as `0x3001` is (§5.2):
`0x2005`, a preview waveform a player hands back for a plain file it played;
`0x2205`, a seek index it worked out for a plain VBR file; `0x3503`, a file it
could not play. A reply would be read as the answer to the next request, and
every one after it would be one behind. **`0x3503` is not only about plain
files:** real NXSs sent it about a rekordbox track, a 24-bit WAV, with track
type 1 (S11 f53269, S12 f26442, to this library's server, which answered
`0x4003`), and a real NXS serving a rekordbox stick answered it with nothing
(S13 f32340). So this holds for every medium we serve.

A tagged plain file's row carries the tag bit, `0x02000001`, and never the
loaded one (E10-E17: 28 tagged rows, none marked loaded).

---

### 5.13 Desktop database sessions *(software observations)*

In a local EXPORT session, rekordbox 7.3.0 on Windows returned two argument
tags on the introduction, root acknowledgement and menu header, and zero
on the footer. The client accepts those lengths in their matching request
contexts. It still checks transaction IDs and the compact field values.
Ordinary player messages retain the twelve-byte tag area. A count above
one million rows is refused before paging, apart from the existing
no-results sentinel.

The [experimental RX3 source](RX3-USB-LINK-EXPORT.md) has a separate
computer listener. It accepts the extended setup there and emits computer
menu rows without changing how the ordinary player server encodes them.
The edited-grid tests exercise the existing player reply against synthetic
DAT and EXT pairs. They establish the bytes this server returns, leaving a
comparison with a physical deck open.

---

## 6. What a device must do to be browsable

The complete list, learned by getting each one wrong in turn:

1. **Announce** on 50000 — keep-alive at least, claim chain to hold a number,
   and that number **must be in 1–4** (F45). Outside it, every later step still
   works and none of them is ever reached.
2. **Emit status** on 50002, unicast per peer at 200 ms, with the slot state set
   (F20/F21). Media presence is advertised here and nowhere else.
3. **Answer media queries** (`0x05`) with true track and playlist counts (F24).
4. **Serve NFS** — and this comes **before** dbserver, which is not the order
   we originally assumed (F46). A portmapper on **UDP/111 is mandatory**: with
   nothing there a deck retries `GETPORT` once a second indefinitely, never
   falls back to the well-known 48276/2049, and never reaches step 5, so it
   does not list us at all. Key filehandles on their first 12 bytes (F28).
5. **Answer the port query** on 12523.
6. **Serve dbserver** on the advertised port, and **never** answer an unknown
   request with `0x4003` (F25).
7. Optionally **answer `0x35`** for LOAD SETTINGS (F38).

The observed sequence, from one load (F46):

```
media query 0x05  ──►  portmap GETPORT ──►  MNT  ──►  12523  ──►  dbserver  ──►  READ
      (t=7.6s)              (t=44.09s)                 (t=44.11s)              (t=52s)
```

An error and an empty folder are indistinguishable on a CDJ's screen, so the set
of menu types you implement is a **user-visible surface**, not an internal
detail (F40).

**And one thing it must do to stop.** A consumer holds an NFS mount and does not
poll us for signs of life, so sockets that simply close leave it retrying
against nothing. Going away means ejecting first: `0x02`, then `0x03` — which is
what draws its `UMNT` — then `0x04`, and only then closing dbserver, NFS and the
announcement, in that order. The states and their timings are in §3.2b.

A stick with no rekordbox library needs the same seven steps, with the answers
of §5.12 in step 6 and its own description in step 3 (§3.3).

### 6.1 Two media at once *(confirmed)*

A player browsing two media on one peer opens **one** dbserver connection and
distinguishes them purely by the descriptor's slot byte (F37). So serving two
media is one server with a library per slot — resolved **per message**, since
both travel over the same connection — not a server per slot.

---

## 7. rekordbox file formats

### 7.1 `export.pdb` *(confirmed)*

4096-byte pages, a reverse index of doubly-reversed row slots, a presence
bitmask, and "strange" chain-head pages that contribute no rows.

**PioString**, the variable-length string, has three forms. The UTF-16 form
(`0x90`) is **little-endian and starts at `offset + 4`** — there is a padding
byte, exactly as in the long-ASCII form (O6).

> `research/05` says big-endian from `offset + 3`, and so did we. The two errors
> **cancel exactly for ASCII**, so encoder and decoder agreed perfectly, a
> 692-track library parsed cleanly, and only non-ASCII names came out as
> mojibake. Round-trip tests cannot catch this class of bug.

Two fields matter that the schema does not name:

- **Row offset `0x5a` is the container** (F34): `.mp3` 1, `.m4a` 4, `.flac` 5,
  `.wav` 11, `.aiff` 12 — 651 rows, no exceptions. dysentery calls it
  `unknown6`. Announce the wrong one and a deck fetches the file, tries to
  decode it as an MP3, and says it cannot.
- The header's `sequence` counter at `0x14` **changes as the deck writes its own
  bookkeeping** — a play count, a history entry. Two pulls of the same 1 MB
  database differed in exactly two header bytes. Any cache keyed on a whole-file
  hash will invalidate spuriously; zero `0x10`–`0x18` before hashing (F13).

### 7.2 ANLZ — `ANLZ####.DAT` / `.EXT` *(confirmed)*

A `PMAI` header then a flat sequence of tags, **big-endian** — unlike the
little-endian pdb that references them. `.DAT` carries `PPTH PVBR PQTZ PWAV
PWV2 PCOB`; `.EXT` adds `PWV3 PCO2 PQT2 PWV5 PWV4 PSSI`.

To *serve* these you must transform them (§5.11). To *consume* them you need the
interpretation instead.

### 7.3 `PIONEER/*SETTING*.DAT` *(confirmed)*

Uniform container, **little-endian**:

```
0x00  u32       header length, always 96
0x04  char[32]  brand / creator / version
0x64  u32       payload length
0x68  payload   0x12345678, one word, then the settings
      u16       checksum, two pad bytes
```

`MYSETTING.DAT` holds 32 settings bytes at `0x70` and is what the `0x36` reply
carries — with the two leading words byte-swapped to big-endian.

Four variants exist and one is understood. `MYSETTING2.DAT` lacks the payload
magic, so its first eight bytes are settings data rather than a header;
`DEVSETTING.DAT` (24 bytes) and `DJMMYSETTING.DAT` (44) carry the magic but have
never been requested over the wire. Nothing in the `0x35` request obviously
selects between them *(unknown)*.

The settings bytes themselves are not interpreted. They look like `0x80`-based
enumerations but nothing maps them to the options on the deck's screen — and
serving needs only to hand over what the medium holds.

---

## 8. Where we deliberately differ from the hardware

Two places, each a considered choice rather than an oversight.

**What a plain medium lists.** A CDJ lists every folder of a plain stick,
empty ones included, and every file named `.mp3`, `.m4a`, `.wav`, `.aiff` or
`.flac`, macOS's `._*` files included, and greys out what it then cannot play
(PLAIN-STICKS.md §2, §7.6). We list only what a player can play: MP3, AAC,
WAV and AIFF, no hidden names, no empty files, no `PIONEER/` or `System Volume
Information`, and no folder with nothing playable anywhere below it. Our ids
are counted rather than FAT clusters (`serve::folder`), and a file whose only
picture is a PNG gets its folder's `cover.jpg`, where a CDJ sends none.

**The key sort** (F43).

A CDJ sorts key names as text, so a library in Camelot notation comes out
`1A 1B 10A 10B 11A 11B 12A 12B 2A 2B` — the wheel positions interleave and two
harmonically adjacent keys land eleven screens apart. **We sort by
`(position, letter)`.** The sort happens entirely on the server and the deck
renders whatever order it is handed, so there is no interoperability cost.

Everywhere else the goal is to be indistinguishable from a real deck. Here being
indistinguishable would mean being wrong.

---

## 9. Known unknowns

| | |
|---|---|
| The fifth prefix word (§5.11) | Must be non-zero; meaning unknown |
| `GET_TRACK_INFO` item 6 | Constant `1` on all four containers |
| Metadata argument 0 | `1` on eight items, `0` on five; no rule found |
| `0x3d03` | We acknowledge it; no capture shows a real reply |
| `0x3b03`, `0x3903`, `0x3001`, `0x3401` | Appear around a loaded track; undecoded |
| The green key indicator | Does not light for compatible keys; no capture shows a deck displaying it over LINK |
| `FOLDER` | Served for a plain medium (§5.12), from emulated captures only; not offered on a rekordbox medium |
| Auto number selection | Not "lowest free"; possibly remembered |
| `0x1400` argument 2 | Names a menu but the reply is the same regardless |

---

## 10. Method notes worth carrying forward

Five bugs came from **deriving** a value that looked derivable, and each
derivation was a proxy that happened to be unique in the evidence then
available: root ids from the request type (F26), then from the item type (F40);
menus keyed on item count (F27/F41); two track-info fields guessed in opposite
directions so they cancelled for the only format ever captured (F31/F34/F35);
analysis bytes assumed to pass through unchanged (F29/F30).

What worked instead was **constructing evidence so each variable moves alone** —
a stick holding one track in all 40 supported formats settled two fields that
three sessions of inference got wrong, and one browse session driven through
every category and sort settled the entire menu surface.

And a negative result is only as good as the instrument's ability to have shown
a positive one. Two findings were contaminated by capturing on a bridge
interface, which floods broadcast but forwards learned unicast directly between
members — so the capture looked healthy while missing everything of interest
(F15, F17). **Verify a tap with unicast, not broadcast.**
