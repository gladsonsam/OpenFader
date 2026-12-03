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
- RTA now follows known input and Return 1–2 channels automatically. Unknown original analyzer sources, unidentified target families, multi-client conflicts and failure/reconnect acceptance remain separate.
- FX `mute` is return mute, not evidence of processor bypass. Whole-slot bypass
  has no verified mapping and must not be invented.
- Input/Return links, groups and native snapshot operations are substantially
  wired already, but their matrix cells lack end-to-end exact-model acceptance.
- Output processing needs separate physical acceptance; input evidence does not
  establish Main/Aux/Subgroup behavior.
- USB signal mapping, restoration/recovery and complete soundcheck acceptance
  still require dedicated physical checks.

The two source audits and talkback implementation delegate completed. The EQ
model implementation delegate was cancelled after the owner's clarification.
There are no delegated hardware operators; the coordinator performs all live
changes and visual acceptance.

## Verification checkpoint

`flutter analyze --no-pub`, `ui_guard.py check`, inventory checks and the Linux build passed. Small-target simulation was also inspected at 1280×800 and 900×640 (`/tmp/openfader-talkback-sim-small-detail/detail-900.png`); its differing Solo options came from its own descriptors. Rust workspace verification is recorded after completion below.

`cargo test --workspace --locked` passed: 587 tests, zero failures. Log: `/tmp/openfader-dl32s-live-cargo.log`. The local mixer tunnel was stopped for repository checks.

## Input bank checkpoint

The input screen now keeps a compact A/B selector directly accessible beside a
styled source dropdown. The dropdown opens one assignment dialog for every
advertised patch bank. The descriptor supplies native source names; the active label
uses only the observed selected slot and an advertised source choice, never a
dormant patch. Clearable banks expose None and can be patched again from None.
Dialogs capture their exact bank/session/guard and retire on peer changes.
Single-bank consumers retain the existing inputSource contract and presentation.

On muted CH7, independent native captures of PID637/638/639 confirmed:

| Operation | A source | B source | Active selector |
| --- | --- | --- | --- |
| Baseline | 1006 (Mic Pre 7) | 2006 (USB 7) | 1 (A) |
| Select B through OpenFader | 1006 | 2006 | 0 (B) |
| Restore A; patch B to USB 8 | 1006 | 2007 | 1 |
| Clear B through OpenFader | 1006 | 0 (None) | 1 |
| Recover B to USB 7 through OpenFader | 1006 | 2006 | 1 |
| Peer changes B to USB 6 while old dialog is open | 1006 | 2005 | 1 |
| Click stale USB 8 choice | 1006 | 2005 (preserved) | 1 |
| Restore B | 1006 | 2006 | 1 |

The USB-selected active source readout changed to USB 7, and analog gain/48V
controls became unavailable. After restoring A they recovered. Preamp gain and
phantom words were unchanged throughout. Final independent capture in
`/tmp/openfader-dl32s-post-input-20261203/observed.json` matched all 5,364 original
values and all names; its stored show ZIP was also byte-identical to baseline.

Initial bank-wiring screenshots: `/tmp/openfader-dl32s-live-ui/input-final-1280.png`
and `input-final-900.png`. The owner requested a simpler presentation; final compact
control screenshots and repeated checks are recorded below. Single-bank simulation with small targets was inspected at
1280×800 and 900×640 under `/tmp/openfader-input-sim-small/`. No frontend tests or
protocol cases were added. The Linux build, analysis, UI guard and inventory
checks passed; workspace gates are repeated after this native metadata change.

An old isolated Linux host survived a UI restart during development. Its process
was explicitly verified against the isolated XDG path, stopped, and replaced by
the current build; production church-PC processes were not stopped. Packaged and
built host hashes matched before the final source-label checks.

The final source presentation uses a compact A/B selector alongside a styled
source-name dropdown; there is no separate active-source caption or edit icon.
The dropdown opens the A/B assignment dialog. Direct B activation independently
read back native selector 0, with A/B patches and preamp/phantom unchanged;
restoring A read back selector 1.

Final compact-control verification:

- Captured and inspected the live Linux app at desktop 1280×800 and tablet
  1024×768: `/tmp/openfader-dl32s-live-ui/source-desktop-final.png` and
  `source-tablet-final.png`. On the tablet, A/B stretch equally across the full
  row and the styled source dropdown occupies the next full row. Single-bank
  simulation with small targets was inspected at these same sizes under
  `/tmp/openfader-source-tablet-sim/`. Earlier 900-wide captures are historical;
  the owner explicitly requested realistic phone/tablet/desktop viewports.
- The source menu carries the original bank snapshot, so a rebuild cannot
  silently replace its guard. Equivalent readback guard collections are compared
  by serialized value rather than Dart collection identity.
- With the final menu, a fresh USB 8 selection read back B=2007 while A=1006,
  active selector=1, and gain/phantom=0 remained unchanged. A peer changed B to
  2005 during a subsequently open menu; selecting the old USB 9 item preserved
  B=2005. B was restored to 2006.
- `/tmp/openfader-dl32s-post-source-compact-20261203/observed.json` matches every
  original observed word, all names, raw firmware and info frames. Only capture
  timestamp and local endpoint differ. The stored ZIP is byte-identical.
- The current Android x86_64 debug APK built and installed. The Device tool
  opened Pixel_API35, but app launch returned `adb exited with code 255` and the
  prescribed snapshot returned `DEVICE_NOT_FOUND` for emulator-5554. Mobile
  launch and visual acceptance remain unverified; no alternate device-control
  route was used. The APK build is not a phone visual pass.
- Analysis, UI guard, inventory consistency and the Linux build passed. Full
  workspace results are recorded after the final run below. No frontend tests
  or desk protocol cases were added.

Final source checkpoint: `cargo test --workspace --locked` passed 587 tests, zero failures. Log: `/tmp/openfader-dl32s-source-final-cargo.log`. The development mixer tunnel and detached Linux host were stopped before repository checks. `cargo fmt --all -- --check` reports pre-existing formatting differences in `crates/engine/src/engine/commands/destination.rs` and `crates/serve/src/web_host.rs`; those unrelated files were left unchanged. The changed DL32S metadata file passes rustfmt.

## Automatic channel analyzer

The EQ page follows the viewed input or Return 1–2 automatically; there is no
manual source dropdown. The existing RTA action releases/reacquires the feed.
The driver keeps a client-owned lease, checks full native enable/source rows and
revisions, confirms writes independently, and restores the original values only
while its selected rows remain unchanged. Peer changes, including ABA changes,
relinquish restoration ownership. A different client cannot replace an active
lease. Acquires require master authority; releases remain available for cleanup.

Master Fader independently established type-2 PID21 enable and PID22 source:
activating RTA on Return 1–2 selected 5000 and enabled it; deactivating changed
PID21 to zero. Input mapping 4000–4031 already had endpoint hardware evidence.
These internal control rows are not public source-picking UI. Telemetry clears
on enable/source transitions and returns unavailable while enable is off/unknown.
Only known, verified original values permit automatic acquisition; an unknown
original source remains blocked rather than guessed or overwritten.

Independent reads during the final running Linux app checks:

| Operation | Enable PID21 | Source PID22 |
| --- | --- | --- |
| Original state before opening EQ | 1 | 4002 (CH3) |
| Open CH7 EQ | 1 | 4006 (CH7) |
| Leave CH7 EQ | 1 | 4002 |
| Reopen CH7; peer selects Return 1–2; leave | 1 | 5000 (preserved) |
| Reopen CH7; peer selects 5000 then 4006; leave | 1 | 4006 (ABA preserved) |
| RTA Off on CH7 | 1 | 4002 (original restored) |
| RTA On on CH7 | 1 | 4006 |
| Open Return 1 EQ | 1 | 5000; live music spectrum visible |
| Start with analyzer disabled; open Return EQ | 1 | 5000 |
| Leave that Return EQ | 0 | 4002 (both original values restored) |
| Explicit development cleanup | 1 | 4002 |

Automatic Return screenshots (source dropdown absent):
`/tmp/openfader-dl32s-live-ui/rta-auto-return-tablet.png` (1024×768) and
`rta-auto-return-desktop.png` (1280×800). `rta-auto-ch7.png` shows a genuinely
quiet CH7 feed. Manual control development also verified that Off removes bins
and peaks; those source-picker screenshots describe the earlier investigation,
not the final UI. No claim of an acoustic transfer-curve measurement is made.

After releasing the automatic lease and cleanup,
`/tmp/openfader-dl32s-post-auto-rta-20261203/observed.json` matched all original
5,364 values, 75 names, firmware and info frames. The stored ZIP is byte-identical.
Multi-client contention, interrupted/uncertain writes, unknown original sources
and complete reconnect acceptance remain unproved; `meters` stays partial.
No frontend or protocol test cases were added.

Automatic analyzer checkpoint: full `cargo test --workspace --locked` passed 587 tests, zero failures (`/tmp/openfader-dl32s-auto-rta-cargo.log`). Clean Flutter analysis, Linux build, UI guard and inventory check passed. The mixer development tunnel was stopped for repository checks. Phone visual acceptance remains blocked by the disappeared Device-tool emulator; no phone screenshot pass is claimed.

`cargo clippy --locked -p openfader-proto-dl32s -p openfader-engine --all-targets -- -D warnings` passed (`/tmp/openfader-dl32s-auto-rta-clippy.log`).

## Anchored mixer choice menus

Bank, layer and mute-group overflow choices use the existing anchored popover
helper with the actual trigger context. Bank/custom-layer choices select
directly and use 44-point rows. The final mute-group popup contains only the
provider's toggle grid: no heading, subtitle, pencil or editing row. Editing
is available through Tools → Banks & groups → Group members; layer editing
is available through Tools → Layers. The picker scroll view owns its scrolling.

Live Linux default-density screenshots were inspected at 1280×800 and
1024×768: `/tmp/openfader-dl32s-live-ui/groups-final-1280.png`,
`groups-final-1024.png` and `banks-final-1024.png`. Actual DL32S group labels
and six group controls are preserved. Bank selection, selected checkmark,
scrolling and Escape dismissal were exercised. The earlier, larger titled
menus and pencil versions are development captures, not final UI.

Small targets and a temporary long custom-layer name were inspected at both
sizes, including direct selection and its checkmark. The isolated preferences
fixture was then removed. A subsequent read-only review corrected an earlier
blank-strip observation: both layer members are visible at the left in the supplied
open-popup and dismissed captures. The unused center area follows the existing
96-pixel strip cap and sparse membership. No rendering change was justified.
No group master was toggled and no membership was changed.

The repository menu rule now requires choices beside their trigger, and Linux
visual-QA defaults use desktop 1280×800 plus tablet 1024×768. Phone acceptance
remains unverified because the Device-tool emulator disappeared. Analysis, Linux
build, UI guard and inventory checks passed. No frontend tests were added; the
Rust workspace remains at the preceding 587-test native checkpoint.

The read-only sparse-layer research delegate completed and reported code/image
findings to the coordinator. It made no changes, launched no app, ran no tests
and used no hardware/device tools. Task:
`node:delegated-task:command%3Amcp%3A9f7ff562-a19e-424b-a0f9-e7e27597d94e%3Adelegate-task%3A345746f0-1283-4689-b3fb-b1444af64d51`.
Its inspected layer captures predate the final titleless/toggle-only popup, so
complete final-menu sparse-layer visual acceptance remains separate. All launched
audits and the talkback delegate are complete; the EQ-model delegate was cancelled.

## Manual connection and home cleanup

The mixer-type label sits above the shared selector; the Automatic explanation
and model-specific/server helper paragraphs are removed. Address/name labels,
padding and borders use shared roles. Model choices, optional server path and
validation remain intact. The shared select can fill a form's bounded width;
existing callers retain their prior default sizing.

The home back-to-mixer button and its redundant shell callback/state are removed.
The existing connected card's Open mixer action re-enters the workspace. A direct
Open mixer action remains available if the active network connection lacks a
listed row. An existing offline session is reopened without reconnecting/resetting
the simulator; its action is labelled Open offline mixer.

Fresh Linux-bundle screenshots inspected at 1280×800 and 1024×768:
`/tmp/openfader-dl32s-live-ui/home-no-back-1280.png`, `add-form-final-1280.png`,
`add-form-final-1024.png`, `add-model-choices.png`, `add-form-validation.png`,
`add-dl32s-staged.png`, `add-server-staged.png`, `add-form-retained-values.png`
and `open-current-mixer-result.png`. Empty-address validation was exercised.
Switching between model/server/Automatic choices retained staged address/name
values, and Open mixer returned to the physical mixer. No valid new connection
was submitted during field staging. Server detection and offline re-entry
acceptance are tracked separately.

A temporary flutter-attach restart did not provide reliable asset state; its
captures were excluded. Final UI acceptance used the freshly built Linux bundle.
Analysis, Linux build, UI guard and inventory checks passed. No frontend or desk
protocol tests were added.


## Slightly shorter mixer chrome

The main toolbar uses six-point vertical padding (four points shorter overall),
while other control bars retain their existing default. The largest channel-name
band is four points shorter; existing layout tier thresholds, small-name tiers,
44-point hit targets and fader law are preserved. Recovered strip space goes to
fader travel. Fresh Linux captures inspected at desktop 1280×800, tablet 1024×768
and short laptop 1280×720 include the two-line GTR Acoustic label. Small targets
were also inspected at desktop/tablet sizes; isolated preferences were restored.
Evidence: `/tmp/openfader-dl32s-live-ui/chrome-before-*.png`,
`chrome-after-*.png`, and `chrome-small-targets-*.png`. Analysis, Linux build,
UI guard and inventory checks passed. No mixer writes or new tests.

Server discovery implementation is delegated to an isolated worktree, using
GPT-6.1 Sol Medium. Task `node:delegated-task:command%3Amcp%3A9f7ff562-a19e-424b-a0f9-e7e27597d94e%3Adelegate-task%3A865f06ba-2837-4945-9edb-e9604f713e53`.
The coordinator owns Flutter mapping, integration accounting and final checks.
All earlier delegates are complete or cancelled; this server delegate is working.
