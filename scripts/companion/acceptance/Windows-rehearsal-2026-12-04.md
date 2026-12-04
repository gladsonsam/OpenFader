# Windows rehearsal — 4 December 2026

This is a development acceptance record, not a signed release or a completed
provider-support certification. The installed OpenFader application was not
replaced. Testing used a private application copy and Companion 5.1.3 with the
OpenFader Local 0.1.2 module. Existing HA mixer/recording/power actions remain.

## Observed results

- One local backend and capture helper; CLI attaches without starting another
  mixer host. Windows Known Folder discovery works with Companion's filtered
  environment. No credential is entered in the module configuration.
- Actual DL32S native inventory: Church show, slots 1 Off, 2 Worship, 3 Friday.
  Native snapshot receipts/readback and continuous Companion feedback exercised.
  A fourth native snapshot, OpenFader rehearsal backup, captured the initial
  current state before recall tests and was recalled afterward. It is retained.
  Original three stored snapshot CRCs remained unchanged.
- Input 1–4 mutes, discovered returns ret/01 and ret/02, and groups 1 All Vocals,
  2 FX, 3 Instruments exercised and restored. Conditional toggle expectation
  rejection works. An uncertain hardware receipt is reported without replay;
  mixer-wide atomicity against another controller is not claimed.
- Real Mackie ASIO capture: 32 channels, 48 kHz. Recording stop finalized files
  while monitoring continued. Durable manual markers and native Worship/Friday
  boundaries survived host restart. An independent Windows Master Fader recall
  supplied the peer-change check; a literal iPad was not used.
- Capture-helper interruption left a recoverable take. Explicit recovery
  produced a complete, decodable WAV while retaining failure/coverage evidence.
  Complete section export correctly refused that uncertain take.
- Windows section export produced full-service and section MP3/WAV/raw tracks
  with explicit main-mix indices [30,31]. All 11 generated audio files decoded
  successfully. Sampled activity analysis discloses unsampled intervals.
- Actual Companion module loading, continuous feedback, C:/D: capacity,
  host-restart reattachment and offline-action rejection exercised. No action
  was automatically replayed after restart. A separate OPENFADER QA page and
  connection were used; existing production buttons were not migrated.
- MCP stdio initialization and recorder-state request worked on Windows.
- Approved normal Windows reboot with an active disposable recording finalized
  927,232 frames at 48 kHz across 32 channels. The manifest was complete, the
  saved clock was not failed and ffmpeg decoded the WAV successfully. After
  sign-in the private copy started with one backend/helper and Companion
  reattached with host and mixer connected. The startup shortcut was restored
  to the original installed executable afterward. This is normal shutdown,
  not a power-loss test.

## Verification and limits

Final Linux workspace tests: 641 passed; Flutter analysis clean. Workspace and
changed-package strict Clippy, UI guard and integration matrix checks passed.
Module tests include a real CLI child and official Companion lifecycle wrapper;
8 tests passed and npm audit reported no vulnerabilities. Linux desktop visual
checks used 1280×800 and 1024×768. No frontend test suite was added.

Physical mixer firmware was not independently parsed or certified. Snapshot
change timestamps describe host ingress and recording timestamps describe audio
callback observation; unknown network/driver/ADC latency is not fabricated.
Earlier unknown annotation names remain unknown. Automatic soundcheck remains
guarded because the available device association does not establish verified
playback/routing identity. This rehearsal does not certify automatic routing,
physical iPad behavior, musical-content channel selection or power-loss safety.

The installed release still needs packaged CLI deployment and an intentional
migration of legacy HA recording/export/shutdown actions. No release was made.
Raw configuration exports and detailed evidence are private under the AV user's
Local AppData/OpenFader/Rehearsal; they must not be committed or published.

## Rehearsal artifacts

| Artifact | SHA-256 |
| --- | --- |
| Windows CLI | 28c8ea12085a4ef9b33c5b3511f5bea447d78e2e6ac8171685d5ef98f6c3b4bc |
| Windows backend | 3addc3d09af9a9163e7c9c13c1060428167f103355bbaa082a731878a74c2e7c |
| Windows capture helper | 0a92013e7f14288caabbd672e502e09e1d32e6916469ae6c939bb40c00032358 |
| Companion module 0.1.2 | 4c010cdc4bcc17d3515ea3ba1ec88a6e914b1495daa6672d8a34410104e4b4a5 |

## Version 1 consolidation

After the rehearsal, package and source manifest versions were promoted together
to 1.0.0. All eight module tests passed, including the real CLI integration.
Companion installed 1.0.0 through its local module API and the QA connection
was switched to it. Host/mixer feedback was healthy before versions 0.1.0,
0.1.1 and 0.1.2 were uninstalled through Companion's guarded API. Only
openfader-local-1.0.0 remains installed. This did not replace production buttons
or install a released desktop application.

Version 1.0.0 archive SHA-256:
`f522a3cb36d718917a01cb2720cb637d97b149234812f113b7c7a5b54eb55d05`.
