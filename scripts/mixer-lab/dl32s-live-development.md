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

- Return1/2 compressor IN/GR/OUT is now wired through nullable telemetry; FX-return dynamics remain unavailable. Final runtime acceptance is pending.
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


## Feature implementation pass (validation deferred)

The owner requested feature code and wiring before a consolidated build/error
pass. Subsequent implementation has not been claimed visually accepted or built.

- Backend server discovery merged from delegate 706e7a9 (parent 1923475): enabled
  native HTTPS and browser HTTP listeners advertise their actual endpoints;
  desktop administration stays private. Discovery runs beside mixer scanning and
  has no mixer dependency. Flutter parses distinct server hints, correlates scan
  requests, deduplicates endpoints, routes native rows through existing trust and
  pairing, and opens browser rows externally. A remote client cannot silently
  attempt a nested native server connection. Server discovery does not enable
  listeners or confer trust. Agent evidence is under
  `/tmp/openfader-server-discovery-evidence/`. Linux isolated discovery and
  withdrawal passed; iOS raw multicast requires Apple-approved entitlement and
  provisioning or a native Bonjour adapter. Phone/other-platform acceptance is
  not transferred from Linux.
- Read-only output-link descriptors and accurate Return mute labels merged from
  delegate 56119c2 (parent 713ebf1). Seven Aux/Subgroup pairs retain both observed
  directional flags, unknown state, revisions and connection generation. Shared
  Rust and Flutter reject writes and exclude read-only controls from presets.
  Mixer setup displays these values. These observations do not establish native
  writable linking/copy semantics.
- Source assignments now use an anchored popup with A/B rows and existing exact
  snapshot guards. Routing source selection, single-route confirmation and batch
  review use bounded anchored popups, with pointer-position/keyboard-focus anchors;
  preview and stale-operation guards remain. No routing write was made here.
- Phone processing no longer scales a fixed reference-width control surface;
  controls and navigation lay out at their allocated width. Physical phone and
  visual acceptance remain pending; the failed emulator is not a visual pass.

Both new implementation delegates are complete; no child remains working. The
output-link delegate task is
`node:delegated-task:command%3Amcp%3A9f7ff562-a19e-424b-a0f9-e7e27597d94e%3Adelegate-task%3Adc4dd3cb-e3f2-46c3-81a5-deee657f83f0`.
No production church-PC app or service was replaced. Coordinator is using Master
Fader computer access for remaining native semantics rather than inferring maps.


## Native output shelf/Q behavior

Master Fader was inspected through church-PC computer use, with independent
native captures. Main Band1 Bell→Shelf changed only parameter PID4416 2→3;
Q4419 stayed retained and the native Q slider disappeared. Subgroup1 Band1
Shelf→Bell changed only4070 3→2 and exposed Q; its baseline Shelf showed no Q
for Bands1/4. Aux1 Bell→low/high Shelf changed only4506 2→3 and4494 2→4;
both Q sliders disappeared and retained Q words stayed unchanged. Changes were
made at existing zero band gain. Original shapes were restored immediately.
Evidence: `/tmp/openfader-dl32s-pre-output-shelf-20261203/observed.json`,
`/tmp/openfader-dl32s-main-shelf-words.json`,
`/tmp/openfader-dl32s-subgroup-bell-words.json`,
`/tmp/openfader-dl32s-aux-shelf-words.json`, and
`/tmp/openfader-dl32s-live-ui/master-fader-aux-shelf-q-hidden.png`.

Implementation is delegated to GPT-6.1 Sol Medium in an isolated worktree:
`node:delegated-task:command%3Amcp%3A9f7ff562-a19e-424b-a0f9-e7e27597d94e%3Adelegate-task%3A1c6d26cf-ae5a-413b-b0a1-a0b782f08931`.
It owns driver applicability, generic conditional presentation and guarded
cross-shape preset transitions. Compilation remains deferred. Other delegates
are complete; this output-EQ delegate is working.


## Native FX presets and transaction ordering

Master Fader's visible FX1 Mute changed only parameter3755 1→0, confirming return
mute semantics; it was restored. Factory preset data was decoded as functional
parameter facts from the installed application's data resource region. No artwork,
UI/QML or proprietary implementation code is included. Source executable length
78,779,904; SHA256 `AF30706CFD0BC65E5C33F425C5A7A5436301FEAE27E250BA2472FC6DB21E0F58`;
file/product-version metadata was absent. Region offset6,553,600 length393,216,
SHA256 `45bdd6790da220714288a4b5611821b5f849f68d4a2f3c3b20452082991aa8d0`.
Research `/tmp/openfader-factory-preset-research/PROVENANCE.md` records194 complete
preset records from388 Qt-validated binary JSON blocks, including70 generic FX.

On muted FX1, native Cathedral - Huge recall emitted only four parameter changes
and algorithm8 last. Eight explicit factory fields stayed at old native values
although the native UI displayed the factory values. Independent fresh-session
snapshot and explicit system GET confirmed that mismatch. A real Decay drag
changed3632 to the displayed new engineering value. Do not substitute native UI
or factory defaults for actual readback.

An explicit complete known-schema13-pair sparse transaction (12 active fields,
algorithm8) confirmed every requested raw word and preserved every unrequested
parameter. A subsequent restore with selector LAST clamped old Plate decay to4
under the still-active Cathedral domain, proving order matters. That word was
corrected after restoring Plate, then selector-FIRST transactions were checked
Plate2→Cathedral8 and Cathedral8→original Plate2. Both independently matched all
13 requested words. Final full capture
`/tmp/openfader-dl32s-post-fx-selector-first-20261203/observed.json` matches all
5,364 original words,75 names,raw firmware/info, and stored ZIP byte-for-byte.
Evidence: `/tmp/openfader-selector-first-fx-preset-dispatch.json`,
`openfader-selector-first-fx-preset-readback.json`,
`openfader-selector-first-fx-restore-dispatch.json`; earlier partial native recall
is in `openfader-master-fader-fx-preset-pushes.jsonl` and research comparison.
These are parameter/readback checks, not acoustic DSP-transfer measurements.

Two implementation delegates are now working: guarded FX user/factory presets
and clipboard (`dde6891d-6533-4077-8e54-0059c64e3097`), and provider-owned immutable
input processor factory catalogue (`82260b27-0b44-489d-b620-d994deebc68e`). The data
research and output-EQ applicability delegates are complete; output EQ merged as
8a541c5. Parent added conditional admission and factory-catalogue parsing/reset.
Compilation remains deferred under the owner's instruction.


## Return compressor telemetry and native FX Reset research

Return meter probing independently observed addresses259/260/261 and263/264/265
as compressor IN/GR/OUT. Native Return1–2 compressor enable plus a threshold
change produced matching nonzero GR and lower output readings; the original
enable and raw threshold were restored. Full capture
`/tmp/openfader-dl32s-post-return-comp-20261203/observed.json` matched baseline
values and names. Evidence: `/tmp/openfader-return-meters-baseline.json`,
`/tmp/openfader-return-comp-native-words.json`,
`/tmp/openfader-return-meters-comp-on.json`. This corroborates parameter-dependent
response, not acoustic calibration. No gate readings or FX-return inference.

Return telemetry delegate `b4a0d3e9-7ba3-47b8-9264-3606624846a5` completed
commit edc638e, integrated as e616573. Six dynamics fields are independently
optional through Rust and Flutter. The307-word shape preserves301 existing
addresses and appends six Return readings; older/shorter shapes withdraw
missing data. Parent applied the precise engine parser patch, preserving partial
rows and cache replacement. Static checks only so far; aggregate runtime pending.
All earlier T3 delegates are complete or cancelled.

Native Reset FX was executed on muted FX1 Plate and FX2 Tape Echo through
Windows MCP. Plate resets source-bank words2–13 to independently observed
values and selects None. Tape Echo sets word1=1, word2=250ms, word4=20,
word5=20000Hz and selects None; other words remain unchanged. These differing
observations do not establish a universal reset template. Exact raw captures:
`/tmp/openfader-native-plate-reset-words.json`,
`/tmp/openfader-native-tape-reset-words.json`. Plate was restored with
selector first and its original12 fields; the full post-Plate-reset capture
matched every baseline value/name/firmware/info. Tape Echo restoration writes
selector first and its original altered words; independent full comparison
is tracked below. Native reset templates are delegated narrowly to a shared
GPT-6.1 Sol Medium worker `verified_fx_reset`; no builds or hardware access.
Parent owns all hardware operations and final integration.

Tape Echo full post-restoration capture `/tmp/openfader-dl32s-post-native-tape-reset-20261203/observed.json` matches all baseline values, names, firmware and info. No persistent mixer state changes from these Reset investigations.

Bounded Reset worker completed shared code: provider default-deny reset hooks,
explicit currently-ready reset targets, guarded command and generic anchored
confirmation. Tape Echo dormant word3 was then deliberately set333 under muted
return; native Reset restored250. The explicit template now includes this word.
The full post-probe restoration capture matches all baseline values, names,
firmware and info. Evidence: `/tmp/openfader-native-tape-reset-dormant-probe.json`
and `/tmp/openfader-dl32s-post-native-tape-dormant-20261203/observed.json`.
All launched workers are now complete or cancelled; none remain working.
Aggregate verification starts after stopping the isolated Linux UI/host and
local DL32S development tunnel. Church PC/production hosts remain untouched.


## Consolidated feature integration and UI follow-up

The feature batch compiled and passed workspace tests:592 passed, zero failed,
four ignored (including the isolated multicast fixture); the discovery worker
ran its isolated fixture separately. Current logs:
`/tmp/openfader-parity-final-cargo.log`,
`/tmp/openfader-parity-final-clippy.log`,
`/tmp/openfader-parity-chrome-analyze.log`,
`/tmp/openfader-parity-chrome-linux-build.log`. UI guard and matrix check pass.
No new frontend or desk protocol tests were added.

The first live reconnect exposed nine Boolean Sweep enable values in the
embedded FX catalogue, which a typed f32 map rejected and panicked session tasks.
The import now canonicalizes only those named Boolean enable values to native
0/1; malformed embedded data fails closed without a session panic. Independent
read-only engine replay now reports28 processor factory rows,70 FX factory rows,
870 destination controls, reset targets FX1/2 at the restored baseline, and
Return compressor rows with null gate fields. Capture:
`/tmp/openfader-host-batch-events.json`.

Through the freshly built Linux app, muted FX1 Copy → Reset → Paste succeeded.
Fresh independent full type5 readback exactly matched the prior Master Fader
Plate Reset snapshot. The complete post-Paste5364-word/name/firmware/info capture
then matched baseline: `/tmp/openfader-dl32s-post-ui-reset-paste-20261203/observed.json`.
This verifies the representative guarded Reset, clipboard and recall-from-None
path, not every factory preset, algorithm or slot combination.

The FX header now puts effect selection and Presets in one compact row.
The popup stays beside its actual bounded trigger, and Reset confirmation is
anchored there. Screenshots: `fx-compact-final-1280.png`,
`fx-menu-final-1280.png`, `fx-reset-confirm-final.png`,
`fx-reset-none-result.png`, `fx-paste-restore-result.png`,
`fx-library-final-1280.png` in `/tmp/openfader-dl32s-live-ui/`.

Bare channel/routing waiting labels are replaced by shared ConsoleStatus
interstitials with icon, progress semantics and reduced-motion handling.
Before channel topology arrives, unusable strip/master placeholders are hidden.
Empty layers retain their real Edit action. The shell also styles real
reconnection/disconnection states and keeps a Connections action available.
Actual same-mixer reconnection frames show the loading panel and then restore
real channel state; no manufactured meter or channel fixture was injected.

The owner found the preceding4-pixel chrome reduction too subtle. The new
desktop bar is60px (previous72px) and large color tape36px (previous44px).
Logo geometry no longer forces the old tall row; hit targets stay at least44px.
Name text uses the16px control role so two lines fit36px, while the combined
identity/name target stays larger than44px. Tier reservation thresholds remain
unchanged; recovered height goes to fader travel. Live screenshots at1280×800,
1024×768 and1280×720 were inspected, including two-line GTR Acoustic at the
short laptop height. Evidence: `chrome-before-further-*.png`,
`chrome-after-further-*.png`, `loading-mixer-final-*.png` in the live UI directory.
Phone and small-target acceptance for this final batch remain outstanding.

Final menu follow-up: the source-bank popup was inspected at1024×768 and
1280×800 (`qa-source-popup-*.png`), and CH7/Mic Pre8 routing confirmation was
inspected beside the actual cell at both sizes (`qa-route-popup-*-final.png`).
It was dismissed without dispatch; baseline routing remains unchanged.
Mixer setup read-only Subgroup/Aux pair rows were inspected at both sizes
(`qa-setup-link-rows-*.png`). A few immediate post-resize/transient frames were
excluded; the listed final captures were allowed to settle. Current1280×720
name tape shows GTR Acoustic on two lines without clipping.
The before/after and actual reconnect captures were displayed inline through
`/tmp/openfader-chrome-comparison.html`. Shared loading, reconnection and
disconnection panels preserve a direct Connections action; initial topology
and membership loading are distinct from an empty saved layer.

Remaining goal work includes broader native family/endpoint acceptance, writable
Aux/Subgroup link semantics, whole-show restoration/import, missing supported
factory families and unsupported-algorithm reset evidence, additional console
controls and platform/USB/soundcheck acceptance. No100% parity claim is made.


## Output-link native behavior — subgroup5/6

The coordinating continuation inspected currentHEADc383e78, then captured
`/tmp/openfader-dl32s-pre-output-link-research-20261203/observed.json`.
The native Sub5/6 pair had both master faders at-120dB and unlinked.
Seven parameter variations (pan, EQ gain, compressor threshold and color) plus
temporary names OF Left/OF Right were applied only to this pair.
All native gesture checks below used Windows MCP on the physical DL32S.

- Link Sub5 overSub6 changed left pan4247 to0 and left flag4251 to1.
  The dormant right settings/name stayed unchanged.
- Native left-initiated unlink cleared4251 and copied active left pan, color,
  threshold, EQ and name into the right member.
- After restoring the exact varied pair, Link Sub6 overSub5 copied right EQ,
  threshold, color and name into LEFT, set both flags4251/4302=1, and zeroed
  both pans. The second flag is not an independent asymmetric-link error.
- While right-initiated linked, native EQ gain, mute and fader edits changed
  LEFT addresses4271,4245 and4246 only. Fader movement was performed with the
  linked pair muted, and changed the fader from-120 to-52.6523dB.
- Native unlink then cleared both flags, copied left mute/fader/edited EQ into
  right, preserving the combined active settings. This does not establish Aux
  send, subgroup assignment or untested field-family semantics.

The full post-native-probe snapshot matched every original value and name after
restoration. Both faders were restored before restoring the original mute states.
`/tmp/openfader-dl32s-post-subgroup-link-research-20261203/observed.json`.

To distinguish firmware copy from Master Fader client logic, Master Fader was
gracefully closed, process count0 independently confirmed, and bounded raw probes
were performed with both subgroup faders at the floor. With Master Fader absent:

- Writing4251=1 linked from left. Writing4251=0 copied the changed left EQ into
  right and unlinked; no explicit copy was sent.
- Writing ONLY right flag4302=1 copied right pan/EQ/comp/color/name into left,
  set BOTH flags1 and zeroed both pans. A following4251=1 was a no-op.
- Writing ONLY left flag4251=0 cleared BOTH flags. A following4302=0 was a no-op.

Thus the mixer firmware owns these representative native operations. An output
link implementation must use the observed native operation, guard all affected
stored and dormant state, and verify all side effects independently. It must not
reuse the input routine's explicit early copy or assume Aux behavior from this.
The raw probes restored the entire parameter bank and pair names. Full capture
`/tmp/openfader-dl32s-post-raw-link-probes-20261203/observed.json` again matched
the pre-research value/name snapshot. Master Fader was relaunched/maximized and
reconnected to PCPF Mixer. Its Show Synchronization selected DL32S as source
(download to the Windows app); Windows Machine was not selected. A fresh full
parameter read after reconnection still matched the pre-research bank.

All14 evidence artifacts and hashes are recorded in
`/tmp/openfader-output-link-research-manifest.json`. Quick Python name snapshots
cover the explicit ASCII pair names; their older decoder can omit an unrelated
Unicode name. Full75-name restoration claims use the independent Rust captures.
The pending-confirmation unlink capture was renamed
`openfader-dl32s-subgroup-unlink-pending-confirm-20261203` and is not counted as
a completed unlink.

The read-only output_link_contract_audit worker completed: output destinations
are not input StripIds, linked dormant DSP records currently need canonical
projection, and master/send/preset/access paths need stable target relationships.
No edits or hardware access by that worker. The output_dispatch_guards worker
completed code-only changes in output_processing.rs, its readback module and
driver.rs: explicit checked dispatch hook, socket-lane context/generation/session
checks, complete parameter/revision/receipt witness including dormant Q and
both pair flags, exact independent originating-session readback. Static rustfmt
parsing and diff checks only; compilation/hardware acceptance of that code is
deferred to the next consolidated batch. Parent also corrected the subgroup
read-only state labels for valid[1,0] links and removed a blanket enable-control
rejection from the shared manual/preset-guard path. Preset opt-in still excludes
enables. System temperature controls remain outside that guarded path.
Both workers are complete; none remain running.

Next: independently probe Aux link/send/tap/mix copy behavior using Aux7/8 with
muted/floor preconditions, then add a neutral stable-output relationship contract
and guarded provider operations. Current native UI is on the Aux7 name popup
showing Link Aux7 overAux8 and Copy Mix/Paste Mix; no Aux mutation performed.
Copy Mix/Paste Mix is a newly observed parity gap and must be tracked separately
from processor clipboard operations. Full goal remains active.

## Aux7/8 and output relationship implementation continuation

Windows MCP inspection of the physical PCPF Mixer (firmware response prefix
`0106000100000002`; full response is preserved in the capture) established Aux7/8 separately from Subgroups. Both Aux
masters were muted and placed at the floor before bounded DSP/send variations.
Main LR and the supplied Return1/2 programme source were preserved. Native
linking from left changed the left flag4981 and reset left independent send pans;
the dormant right record remained stored. Linking from right5071 copied its
settings into the LEFT active record and set both directional flags. Native
linked edits independently changed left master fader4978, GEQ4994, CH7 send
level705, independent send pan707 and shared tap4974. Native Use LR Pan initially
redirected the pan gesture to input LR pan646; that one gesture was immediately
restored to its original raw value. Turning Use LR Pan off changed4976; subsequent
independent Aux pan used707. OpenFader must withhold independent Aux pan when
Use LR Pan is on rather than edit its dormant value.

Native unlink copies the active settings into the right record, including source
send levels and mutes, master controls, tap, Use LR Pan, color, name, GEQ, filters,
PEQ and delay. Right independent send pan is retained; it must not be fabricated
from the left. Differing CH3, CH7 and Return1 send levels expose representative
source copies in the full bank. These observations do not certify every physical
source/endpoint or acoustically calibrate the DSP.

Master Fader was then closed (process count0), and the same link operations were
performed with ONE raw flag write per transition. The firmware independently
performed the same copies. A separate floor-only master probe established Aux
Use LR Mute(+1), output mute(+3) and integer icon(+5) copying. Changing Use LR Mute
off itself seeds source mute records from LR, an observed native side effect.
Subgroup right-link additionally proved mute(+0), fader(+1), LR assignment(+3)
and icon(+4) copy into left, with both pans centered. Input subgroup assignment
alias semantics remain unproved and are unavailable while linked.

Evidence: `/tmp/openfader-aux-raw-link-probe.json`,
`/tmp/openfader-output-master-copy-probe.json`,
`/tmp/openfader-subgroup-master-copy-probe.json`, and the source-bound list of
17 checksummed artifacts `/tmp/openfader-aux-link-research-manifest.json`.
The output-master helper first restored every parameter but failed its assertion
because name56 had not been restored; the immediately following subgroup helper
restored the name before proceeding. A final independent Rust capture
`/tmp/openfader-dl32s-post-output-master-copy-20261203/observed.json` matches
ALL5364 original values and ALL75 names in the pre-Aux baseline. Master Fader was
relaunched after this check. The capture `aux-right-linked-edits` raced the unlink
transition and is excluded as a before witness; the fresh complete quick bank
`/tmp/openfader-aux-right-linked-geq.json` establishes the actual pre-unlink values.
The early pre-Aux capture included Aux8's staging mute and is likewise not the
original restoration baseline; use `post-raw-link-probes`.

Code-only workers added the optional stable-target output relationship contract,
provider canonical projection and link transactions, engine gesture-time witnesses
and scene send guards, and Flutter canonical/master/preset/access wiring. Output
relationships are separate from input StripIds/stereo_pairs. Unknown/malformed
relationships fail closed. Core/default providers opt out. Full native parameter,
global and name witnesses retain dormant fields and observed ABA revisions;
commands recheck authority in the serialized socket lane. Full output-link scene
persistence remains absent. Backend integration and final runtime/gate/visual
acceptance for this batch remain pending; none of these captures certify100%parity.

### Live integration caught a native bulk-refresh fault

The actual OpenFader Aux7/8 link UI first reported uncertainty despite the
hardware link bit being accepted. A received raw observation for CH29 VCA3
assignment3071 contained20250795 instead of a Bool. This was not waived as a
false ABA. A loopback recorder captured the original incoming TCP bytes under
307-word metering: a type5 bulk from1 contained3071=`0x013500ab` and3072=
`0xff031308`, with a VALID body checksum, while earlier bulk replies and fresh
independent reads supplied0. The words resemble a meter header; their precise
firmware cause remains unproved. Checksum enforcement or ShowStatus packet
classification alone would not repair this observed payload.

`/tmp/openfader-live-wire-in.bin` and its `.analysis.json` retain the packet
proof. Bounded native GET(0x12) replies match every5257 parameter and107 global
word against baseline with307 meters active. Requests of128/256 returned a
truncated count on this firmware; provider runs use64. Eight concurrent reads
completed the entire plane in1.292seconds, compared with9.717seconds sequentially.
Proofs: `/tmp/openfader-bounded-read-proof.json` and
`/tmp/openfader-parallel-read-proof.json`. Names-only alternatives did not prove
usable, so production retains full6 for same-session names and then repairs
values with validated GETs; no candidate opcode was added.

The provider now registers native Bool-domain admission. A malformed value
payload is withheld in full and its covered words become unavailable until
valid evidence returns; previous valid raw values/revisions are preserved,
never coerced. Exact request-correlated GET shape validation occurs before
native cache ingestion. Initial seed and whole-link transactions receive complete
bounded repair; ordinary DSP/FX writes refresh only their guarded addresses.
Whole links wait for all75 fresh name receipts before repairing values, preserving
the observed native ordering. External unsolicited malformed bulk recovery still
needs acceptance: pending words remain protected until admitted data, a targeted
or whole repair, or reconnect. No automatic external-recall repair queue was added.

With this path, actual UI left-link, unlink and right-link succeeded. The output
picker collapsed the pair, and output processing showed only canonical Aux7–8.
A real linked Band1gain gesture independently changed LEFT5047 to0.6666667 and
left right5137 at0. The gesture then exposed a native mutex reentrancy defect:
the output writer invoked the engine relationship callback while retaining the
same native mutex that the callback reacquired. The isolated host was stopped;
Aux7/8 remained muted at the floor and were independently unlinked for restoration.
The provider worker is correcting callback lock ordering before final verification.

### Callback correction and final representative UI result

The provider fixed five callback-under-native-mutex sites (two output DSP,
two FX and routing reservation) and repeated final authority after dropping
cache guards. An independent read-only engine worker confirmed the reentrant
EQ paths and found no additional reachable inversion in the inspected master,
send, assignment, tap, link and solo paths. No checks were removed.
The actual linked Aux7/8 Band1gain retry now completed with UI confirmation
`0.67dB`, graph and output state remaining available. Independent readback
`/tmp/openfader-lock-fixed-linked-eq-readback.json` showed5047=
0.6666666865348816 and5137=0. A new authenticated observer received2000 events
and live Return1/2 compressor rows after the edit, establishing that the host
and telemetry continued. This is representative parameter/readback evidence,
not acoustic calibration or every-family certification.

Final source-direction Aux link/unlink and Subgroup5/6 right-link/unlink were
exercised through actual Settings controls. A few click captures missed the
small button; centred clicks opened the editor normally and are the accepted
interaction evidence. The final independent capture
`/tmp/openfader-dl32s-final-output-restored-20261203/observed.json` matched every
original5364 value and all75 names in `pre-app-output-links`. Main/Return programme
routing was preserved, and Windows Master Fader remained connected on Main with
active meters. The isolated Linux host/tunnel were stopped before workspace tests.

The user's silence-mark correction is committed as2ae795d: all ruler marks now
use the same fader travel coordinates, so negative infinity shares the green
meter floor instead of the well's bottom padding. No fader-law or command-value
change. Visually inspected live Linux1280×800 and1024×768 captures:
`fader-infinity-aligned-1280.png`, `fader-infinity-aligned-1024.png` under the live
UI directory. The before/after crop was shown inline from
`/tmp/openfader-infinity-alignment.html`. The broader live mixer/link UI gallery
was shown from `/tmp/openfader-output-link-gallery.html`.

Remaining acceptance and parity work includes external malformed-bulk/recall
recovery, output-link scene persistence, linked input subgroup assignments and
output pan, additional native copy-mix/library/processing coverage and physical
phone/platform verification. Output processing's floating-label selector and
persistent success row also need the same compact styling policy as the revised
connection controls. No100%parity or completed integration cell is claimed.
All native contract/Flutter/engine/provider and audit workers are complete;
none are still editing or blocked. Coordinator owns final gates and accounting.

Final workspace verification initially exposed the existing relay fixture's empty GET acknowledgements and acknowledgement echo loop. That fixture now answers the verified GET shape from its explicit test state and ignores client acknowledgements. Its existing relay assertions are unchanged, and no test cases or frontend suites were added. The19 existing DL32S library tests pass; the full final workspace run is being consolidated.

Final combined gates passed after the fixture maintenance:592 workspace tests
passed,0 failed,4 ignored; strict targeted Clippy across core/transport/DL32S/
engine/serve all targets passed; `flutter analyze --no-pub`, `ui_guard.py check`,
integration inventory (33models/32features/717cells) and diff checks passed.
Linux desktop and native host builds passed. Manual live visual review covered
1280×800 and1024×768 with large targets, and1280×800,1024×768 and short1280×720
with small targets. Bus-link rows also fit1024×768 with small targets
(`final-links-small-targets-1024.png`). Both densities preserve the corrected
meter-floor alignment, visible channel identity and usable fader travel. No900px
capture or phone acceptance was substituted. The isolated density preference
was restored to its original value after these checks.

The final1024×768 large-targets Aux editor was inspected and dismissed without
applying (`final-links-large-targets-1024.png`). The original density preference
and1280×800 live mixer view were restored. The current source/evidence binding,
full firmware bytes, binary and verification-log hashes are retained in
`/tmp/openfader-output-links-implementation-manifest.json`.
