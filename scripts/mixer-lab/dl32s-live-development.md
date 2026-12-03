# DL32S live development — 2026-12-03

This is a developer work record, not a full-parity or integration-completion claim.
The owner requested one normal functional EQ, without a Modern/Vintage selector.
Model-selector work was stopped; no such UI or conditional model metadata shipped.

## Environment and preservation

- Physical DL32S, control service reached through the configured `churchserver`
  SSH alias. The church Windows PC runs Master Fader and has a DL32S USB endpoint.
- Firmware reply begins `0106000100000002`; the full raw response is retained in
  the observed-state capture. The application currently reports firmware as
  unparsed; do not convert this capture into a guessed version string.
- Continuous playback on Return 1–2 into Main L/R was supplied by the owner.
- Initial independent capture: 5,364 observed words across parameter/system
  spaces, 75 names, and an 11,395-byte stored `Show.zip`. Python ZIP integrity
  checking passed. Stored shows do not certify restoration of current unsaved
  edits or safes.
- `capture_state` is a read-only developer example. It saves observed state before
  attempting the separate stored-show transfer; it does not restore or recall.

Initial artifacts (private local development captures, outside Git):

| Artifact | SHA-256 |
| --- | --- |
| `/tmp/openfader-dl32s-live-baseline-20261203/observed.json` | `d635acc0478e910185d923d66fd0bc401644804cd49a5d10da588802ee876b53` |
| `/tmp/openfader-dl32s-live-baseline-20261203/Show.zip` | `04621d87449fecbd5ae4556f475e90b241bf61e4b40bb9973f9ee136b02d7108` |

The initial Return EQ investigation changed only model/frequency/Q words. All
5,364 observed values and all names matched the baseline after exact raw-value
restoration, independently captured in
`/tmp/openfader-dl32s-restored-baseline-20261203/observed.json`.

## Normal EQ checks

On muted CH7, through the running Linux OpenFader app:

- Band 1 graph drag changed native frequency PID685 from 80 to 131.331 Hz and
  gain PID684 from 0 to 3.98601 dB, observed by a separate native client.
- Band 2 graph drag independently changed PID681 from 250 to 534.32 Hz and
  PID680 from 0 to -3.14685 dB.
- A separate native client changed Band 3 PID676/677/678 to -2.5 dB, 3333 Hz
  and Q 3.2. OpenFader showed all three incoming values and updated its curve.
- The seven changed CH7 words were subsequently restored to their original raw
  values. After the talkback checks, a separate full capture matched all 5,364 original words and all 75 names; the stored show ZIP also remained byte-for-byte identical. The comparison is retained in `/tmp/openfader-dl32s-post-talkback-final-20261203/observed.json`.

These checks establish control/readback synchronization for those operations.
They do not measure the acoustic transfer curve, certify all EQ endpoints, or
transfer verification to Returns, FX Returns, outputs or other firmware.

Manual screenshots:

- `/tmp/openfader-dl32s-live-ui/connect-result2.png`: live mixer, 1280×800.
- `/tmp/openfader-dl32s-live-ui/ch7-eq-peer.png`: outgoing/incoming EQ edits.
- `/tmp/openfader-dl32s-live-ui/talkback-final-1280.png`: final talkback surface.
- `/tmp/openfader-dl32s-live-ui/talkback-final-900.png`: 900×640 detail surface.

## Talkback implementation and live checks

The shell owns each provider-opted-in gesture controller and calls `poll()` from
the existing shell ticker. Mixer setup supplies pointer, keyboard and semantics
actions, a locally saved Momentary/Latch/Auto preference, and interruption
cancellation. It uses the existing guarded write plus independently verified
receipt; no new mixer parameter, timer or fabricated success was introduced.
Auto's 500 ms threshold is explicitly a local OpenFader choice.

At baseline the native source was None, level was at the floor, and no talkback
destinations were assigned. These settings were preserved during enable checks.
Independent native `SHOW_STATUS` reads of system PID87 returned:

| Action | Independently observed enable |
| --- | --- |
| Momentary held / released | 1 / 0 |
| Latch first / second completed tap | 1 / 0 |
| Auto first / second short tap | 1 / 0 |
| Auto held / released | 1 / 0 |
| Escape while held | 0 |
| Peer turns OFF then ON during our hold; our release | 1 (peer activation preserved) |
| Explicit peer cleanup | 0 |
| Quick Momentary press/release | 0 after completion |

The independent read response was `[87, 66048, value]`, identifying system space
2, one word, PID87. A UI label alone was not counted as hardware evidence.
Pointer focus was explicitly assigned to the isolated Linux window for these
checks. An earlier independent-probe tunnel disappeared; that attempt was not
counted. The app's separate tunnel remained available.

Outstanding acceptance includes disconnect/reconnect and lifecycle cases,
physical talkback audio, every advertised global-control domain, and the full
native-console inventory. Keep `console_controls` partial. No frontend tests or
desk protocol tests were added or expanded.

## Remaining audit findings

- Return/FX-return independent dynamics IN/GR/OUT telemetry is not integrated.
- RTA follows Master Fader's shared source; automatic acquisition is disabled.
- FX `mute` is return mute, not evidence of processor bypass. Whole-slot bypass
  has no verified mapping and must not be invented.
- Input/Return links, groups and native snapshot operations are substantially
  wired already, but their matrix cells lack end-to-end exact-model acceptance.
- Output processing needs separate physical acceptance; input evidence does not
  establish Main/Aux/Subgroup behavior.
- The input screen hides A/B activation behind the input-patch surface and shows
  an unavailable active-source label for this provider. Fix the descriptor/UI
  wiring without treating a dormant patch as the active source.
- USB signal mapping, restoration/recovery and complete soundcheck acceptance
  still require dedicated physical checks.

The two source audits and talkback implementation delegate completed. The EQ
model implementation delegate was cancelled after the owner's clarification.
There are no delegated hardware operators; the coordinator performs all live
changes and visual acceptance.

## Verification checkpoint

`flutter analyze --no-pub`, `ui_guard.py check`, inventory checks and the Linux build passed. Small-target simulation was also inspected at 1280×800 and 900×640 (`/tmp/openfader-talkback-sim-small-detail/detail-900.png`); its differing Solo options came from its own descriptors. Rust workspace verification is recorded after completion below.

`cargo test --workspace --locked` passed: 587 tests, zero failures. Log: `/tmp/openfader-dl32s-live-cargo.log`. The local mixer tunnel was stopped for repository checks.
