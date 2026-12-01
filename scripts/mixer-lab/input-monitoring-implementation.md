# Recorder input monitoring

Developer notes for the live host monitor path. This is not hardware support
certification. Windows / Mackie ASIO / VB-Cable and both required iOS simulator
checks remain Testing needed until evidence is recorded for the exact build.

## Architecture

One host-owned input stream supplies independent recorder and monitor queues.
The recorder receives original 24-bit capture samples before the monitor copy.
Its writer, WAV segments, capture provenance and manifest remain independent of
monitor gain, routing and endpoint state. Recorder queue overflow remains a
recording failure; a full monitor queue drops only monitor data and counts it.

The monitor uses CPAL 0.18.2's explicitly selected WASAPI host (event-driven,
shared-mode output). It selects the exact playback endpoint ID, never the Windows
default device. Only stereo endpoint mix formats are advertised initially.
Mixing and Rubato 5.1.0 asynchronous sinc resampling run on the output thread,
not the ASIO input callback. All processing buffers are allocated at startup.

Input routing is a per-channel enable, trim and constant-power pan followed by
master trim/mute. Gain controls update atomics and are smoothed on output without
reopening either stream. There is no AGC, compressor or mastering plugin host.
Samples exceeding full scale are counted and clamped to prevent integer wrapping;
this is not a musical limiter. Leave headroom and do processing downstream.

The input queue holds 250 ms and targets approximately 80 ms occupancy. A bounded
PI controller adjusts resampling up to +/-1,000 ppm. Input gaps, starvation and
stale backlog reset/reprime the monitor, with counted silence and a fade-in.
Counters include startup priming silence; compare counter deltas after startup.
Meters decay on the output clock; health checks and UI reads do not consume
each other's peak values.
Actual end-to-end latency must be measured; the queue target is not total latency.

Endpoint initialization has a bounded response wait. Normal output changes wait
up to 200 ms for the previous worker to close, then report a retryable error.
Retained capture control reads must not kill the helper on timeout; request
sequence tags allow late replies to be drained on the next command.
Endpoint initialization runs outside the capture callback. Endpoint teardown occurs
outside recorder command handling and requests immediate output silence. A
previous output worker still opening/closing prevents another worker from being
spawned, so a stuck native endpoint cannot accumulate retry threads. A driver
that never returns may require restarting the host after recording ends.

## Church PC setup

1. Keep the Mackie ASIO driver at its verified 48 kHz setting and buffer size.
2. In Recorder, select the real input interface. In input monitoring, select
   CABLE Input (VB-Audio Virtual Cable) as the playback endpoint.
3. Enable USB input 31, pan fully left; enable USB input 32, pan fully right.
   Leave other inputs disabled. These are installation settings, not generic
   defaults or inferred mixer mappings. Start at 0 dB trim and check headroom.
4. Enable saved automatic monitoring startup and save. This starts monitoring,
   not a recording. Check output and meters before unattended use.
5. OBS and Zoom select CABLE Output as their ordinary Windows recording device.
   Remove/disable obs-asio for the acceptance run. Avoid routing cable capture
   back to cable playback through OBS monitoring or Windows Listen.
6. Set compatible 48 kHz Windows cable formats where available. Disable unwanted
   endpoint enhancements/communications ducking and document those settings.
7. Use the installer option to start OpenFader at Windows sign-in. For portable
   installations use `scripts/set-monitor-startup.ps1 -Executable <full-path>`;
   `-Disable` removes that shortcut. Windows must sign into the configured user;
   this is not a pre-login Windows service or an automatic-login configuration.
8. Measure lip-sync and add video delay as necessary.

The actual endpoint ID and input layout are saved by configuration; no code
assumes that channel 31/32 exist on another device. Refresh/review assignments if
the selected interface or layout changes. Starting after device absence requires
checking the visible retry/error status rather than assuming audio is live.

## Acceptance on Windows

Capture independent PCM cable WAVs while recording all ASIO inputs. Use a known
continuous signal for transport analysis, then representative speech/choir/silence.
`python3 scripts/check-monitor-wav.py cable.wav --min-run-ms 5` reports exact-zero
runs. It also accepts chronological same-format segments. It supports integer
PCM16/24/32 WAV; export float recordings to integer PCM without adding dither for
this exact-zero diagnostic. Intentional source silence is not a dropout.

Check for repeated/missing content and correlate suspicious times with source
multitracks and monitor/recorder counters. Account for resampling drift and gain;
processed cable samples are not expected to be bit-identical to raw tracks.
The script is diagnostic only and deliberately does not declare a pass.

Required run: three hours with OBS encoding, FreeShow and Zoom active, plus a full
service rehearsal. Exercise recording stop/start and segment rollover without
stopping monitoring, cable removal/reconnection during recording, delayed ASIO
availability at startup, host/UI reconnection, device layout change, and manual
soundcheck conflict handling. Assert no unexpected recorder loss, no unexplained
program discontinuities, bounded memory/queue latency, and recoverable errors.

Record physical model/firmware, driver versions, ASIO buffer, cable mix formats,
OBS/Zoom settings, CPU model, duration, checksums and build source identity.
Measure callback deadlines and scheduling/DPC stalls, not just average CPU.
Initial budget: added monitor CPU below 10% of one logical core on average,
p99 processing below 25% of its audio-block duration, whole-machine sustained CPU
below 80%, and measured capture-to-cable latency below 150 ms. These are acceptance
targets awaiting the actual PC, not established performance claims.

## Local verification — 2026-11-30

On this Linux workspace, using Rust 1.100.0 and Flutter 3.50.0:

- `cargo +1.100.0 check --workspace --locked`: passed.
- `cargo +1.100.0 clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `cargo +1.100.0 test --workspace --locked -- --test-threads=1`: passed;
  571 passed, 0 failed, 3 existing ignored tests across 43 suite results.
- Windows MSVC cross-build of the native host/helper binaries: passed using the
  pinned ASIO SDK checksum from `provision-windows-ci.ps1` and cargo-xwin.
- Windows audio/serve all-target Clippy with `-D warnings`: passed. This compiled
  the actual WASAPI, ASIO and realtime-priority branches; it did not execute them.
- Flutter analyze, UI guard and integration inventory check: passed.
- Linux desktop debug build: passed. Manual isolated desktop smoke reached
  Connections, Work offline, Recorder and the monitoring panel. The panel visibly
  reports the Windows requirement on Linux. No frontend test suite was added.
- PCM24 diagnostic smoke detected an injected 672-frame / 14 ms zero run on both
  channels. Audio tests cover drift, routing across 2/18/32/64 input layouts,
  bounded fanout, control detach failures and interrupted native capture retaining
  queued PCM without publishing a complete take. Host fixtures cover retained
  sessions, non-killing IPC deadlines, correlated late replies and unattended
  startup without UI polling.

A strip-lock WebSocket timing test failed during overlapping compilation, then
passed both on an untouched HEAD snapshot and in the final serial workspace run.
Its source/criteria were not changed. No hardware or simulator evidence was
invented, and no integration cell was marked complete. The full Windows Flutter
bundle/installer, actual cable audio, service-length soak and both required iOS
simulators remain unverified here. Changes are left uncommitted alongside the
pre-existing working-tree edits.

Builds used `CARGO_INCREMENTAL=0` and disabled development/test debug symbols.
The final Rust build directory was about 5 GB with about 101 GB disk space free.

## Recording during Windows shutdown

The host owns a hidden top-level Win32 window independently of Flutter. It
acknowledges `WM_QUERYENDSESSION` immediately and finalizes only after a confirmed
`WM_ENDSESSION`; cancellation leaves transport unchanged. Host shutdown priority
is above the UI/helper default so the writer can finish before its process is
asked to exit. The window thread waits up to 20 seconds for the existing recorder
Stop command and confirmed host shutdown; neither the audio callback nor a Tokio
worker is blocked. Windows may still impose its deadline or allow a user to force
termination. This does not provide power-loss protection.

Validation includes fixture checks for finalize-before-helper-close and failure
propagation, plus a Windows-native synthetic message test that queries, cancels,
and confirms a session end without opening any audio device or shutting down the
PC. A real shutdown/sign-out during capture remains Testing needed. Ordinary Quit
retains its active-recording protection. Existing incomplete takes are not
rewritten by this change; preserve uncheckpointed bytes before using recovery.

Recorder waveform inspection also provides a labeled +24 dB display gain. This
scales only the painted waveform, with visible clipping confined to its lane;
recording, playback and export samples are unchanged. Quiet waveform appearance
alone cannot establish that a channel was not recorded.

## Saved take audio gain

Complete takes offer Audio gain presets from -24 to +36 dB, saved as
`audio_gain_db` metadata. Set this with capture, monitoring and playback stopped.
Playback reads the setting when starting its worker; WAV and mono-track exports
apply it in bounded PCM blocks, and the existing stereo sum applies it after its
anti-overflow scaling. Saturation prevents integer wrap but is audible clipping,
not a limiter. Leave headroom. The take's raw WAV segments and waveform cache
remain original; display waveform gain is independent. Native take copies keep
original samples plus gain metadata, so reimport does not apply gain twice.
Old takes without the key retain bit-exact unity export. No gain is baked into
raw recording, and this is not microphone preamp gain or automatic leveling.
Hardware playback/export level checks and iOS simulators remain Testing needed.

## Recorder timeline navigation

Ctrl-scroll (Cmd-scroll on macOS) zooms around the pointed time; Shift-scroll pans
horizontally. Pointer-signal handling sits inside the scrollable content so it
claims modified wheel events before ordinary scroll views consume them. Normal
wheel/drag scrolling remains available. Touchscreen pinch also pans horizontally;
native trackpad pan/zoom is supported separately, with vertical track scrolling.
Zoom spans 1–256x internally; the ruler shows time rather than an arbitrary zoom factor. Fit take returns to the whole timeline,
including live recording. User navigation suspends follow; Follow recording
explicitly resumes it. The overview remains a quick position navigator.

Waveform size is labeled separately from Audio gain. Transport labels explicitly
identify input monitoring, loop editing and stopping playback to return to live.
A gesture hint is available on the timeline. No page ticker or frontend test suite
was added. Linux build/boot and analysis do not establish touchscreen/trackpad or
iPad/iPhone acceptance; those manual checks remain Testing needed.

## Monitoring to playback handoff

The previous host counted the monitor-only input helper as active recording.
`prepare_soundcheck` therefore fell through to `unknown action`, even though it
is a read-only routing-profile probe. A new host regression reproduces that
exact response on the previous implementation and passes with the fix.

Preparation now leaves monitoring running. Confirmed Play entry verifies that
the helper is stopped (not recording), stops monitoring, and waits for the owned
helper process to terminate before opening playback. This runs in the existing
asynchronous backend operation so the actor can answer state and cancellation
requests. A failed or uncertain stop cannot open output. Active capture remains
blocked by the existing guard. Early cancelled reservations cannot poison a
later playback attempt.

The monitor resumes from its exact saved device/configuration only after output
termination and confirmed live routing, including after failed playback entry.
Manual and sign-in-started monitors follow the same rule; explicit Stop monitoring
cancels restoration. Nothing rewrites routing options or transfers hardware
verification between mixers or OS audio drivers.

The UI treats monitor startup as pending, uses the already reported device list
while monitoring, and gates preparation on the host's explicit capability. Old
hosts give an update/restart instruction instead of exposing command identifiers
or `Bad state`. Transient device-list refresh failures retain the last known
list; technical command failures remain in debug logs while UI messages identify
recovery. Genuine recording, endpoint and routing-recovery failures remain visible.

Validation includes host regressions for read-only preparation, acknowledged
input/output order, manual/automatic resume, active-recording protection, failed
input stop, failed playback entry, explicit monitor Stop, responsive cancellation,
unsupported hosts and fresh reservation after cancellation. These fixtures do
not establish Windows ASIO/VB-Cable signal or timing acceptance; those physical
checks remain Testing needed. No frontend or desk-protocol tests were added.

Linux validation: 585 workspace tests passed (3 ignored), workspace Clippy,
Flutter analysis, UI guard and integration inventory checks passed. The normal
Linux bundle launches; manual fixture captures cover successful mapping/playback,
monitor startup, old/unsupported hosts and disconnect recovery at 1280×800 and
900×640. These captures exercise the real recorder screen and shell store with
fixture transport responses, not physical audio devices.

## Desktop tray lifecycle

Appearance & controls exposes saved Close to tray (default on) and Windows Start
at sign-in in the tray. Explicit Quit sits at the bottom left of the Settings sidebar
(or the compact Settings overview). Preferences save without success messages.
Windows startup shortcuts use `--start-in-tray`; the installer, portable startup script and settings use the
same flag. The Windows runner suppresses its first-frame Show for that launch;
Dart defers maximized-window restoration until activation. Existing enabled
user startup shortcuts are updated to the current executable/flag. Regular app
launches still show the UI. Windows double-click restores/focuses the window;
right-click offers Show and Quit. Background startup does not reveal an existing
instance. The tray uses the bundled PNG: the GDI+ loader cannot decode the
PNG-compressed frames in the ICO. The Windows runner forwards raw WM_CLOSE to
Dart's saved close policy and only permits native termination after guarded Quit;
nativeapi's raw WM_CLOSE observation cannot veto destruction.
On desktop panels without a usable tray, closing/minimizing must retain access to the UI rather than strand a hidden app.

UI/tray Quit shares the existing guarded stop/finalize flow. It additionally
discovers a previously running local host when the shell uses Work offline,
without launching a replacement. Unknown routing recovery blocks termination;
remote hosts and unrelated processes are never killed by executable name.
The host transport closes its WebSocket and waits for its listener to close.
An isolated Linux real-host check confirmed authenticated shutdown returns success,
exits the host process with code 0 and removes its private descriptor. This does
not certify native Windows tray/shortcut operation or real driver teardown.
Windows sign-in, close-to-tray, double-click, both Quit paths, recording finalization
and Task Manager process exit still require manual target-PC acceptance.

## Settings simplification

Settings use standard switches through `ConsoleSwitch`; mixer performance keys
retain their existing controls. Routine preference saves are silent. Repeated
hints are removed; access-limit scope is available on hover, unavailable reasons
remain visible, and deletion/reset scope stays in confirmation dialogs.
Successful network mixer and remote-host connections always save their actual
address and driver. The retired rememberRecents value is no longer read, so an
older saved false value cannot disable remembering. Explicit Forget remains.
Offline simulation is not added to network recents. No provider topology, range,
fader law or native option defaults change, and hardware verification does not
transfer between providers.

Validation on 2026-12-01: Flutter 3.50.0 analysis and Linux debug build passed;
manual Linux/Xvfb captures at 1280x800 and 900x640 covered Settings pages, standard
switches with large targets on/off, and left-aligned Quit in the sidebar and
compact overview. A tray-preference change persisted to isolated app storage.
The Rust workspace suite passed (576 tests, 3 ignored); UI guard and integration
inventory checks passed. Windows runner sources passed MinGW C++17 syntax
checking against pinned Flutter headers. These checks do not replace Windows
sign-in/tray/recording-exit acceptance on the target PC.

## Channel send source layout

Shared destination choices use compact per-send dropdowns instead of repeated
full-width source/detail panels. Layout uses the allocated send width and
retains fader travel first; narrow sends wrap the selector below the fader.
Options and numeric values come only from the provider descriptor. A tooltip
and semantics preserve the all-inputs destination scope; unknown values remain
unavailable and accepted values remain explicitly unconfirmed. Numeric-only
controls retain their existing editor rather than inventing enum choices.
Selection retains connection/access/strip and descriptor guards, waits for the
existing destination-control write/readback result and shows failures in place.
Menu state is keyed by the descriptor so an open stale menu cannot target a
new setting. No send law, native mapping or protocol test changes were made.

Linux manual visual review on 2026-12-01 used the actual send widgets in a
removed, temporary preview fixture at 1280x800, 900x640 and 480x640, with large
targets on/off and long destination names. It covered the DL32S advertised
Pre DSP/Pre Fader choices, the differing FX Post Fader/Pre Fader choice set,
different destination counts, selected values, unavailable state and rejected
writes. This is UI fixture evidence, not native write/readback or hardware
acceptance. DL32S has no matching lab emulator; physical verification remains
Testing needed. Simulator sends do not inherit the DL32S source controls.
Flutter analysis, Linux debug build, UI guard, integration inventory and the
Rust workspace suite (576 passed, 3 ignored) passed.

## Recorder arrangement and selection color

Record and Playback both use `RecorderArrangement`. Record retains its own
transport and monitor/dropout status while displaying live capture waveforms,
playhead and the existing take preview. Before a take exists, empty lanes use
only the selected OS audio interface's channel count, names and sample rate;
unknown layouts remain unavailable. Fit, zoom, waveform display gain and follow
remain display/navigation operations; no capture, playback or export gain changes.
The shell remains the only snapshot/meter ticker.

Selected keys, Settings navigation and mixer output filters use the accent
rather than a white fill. The timeline overview viewport also uses the selected
accent role. The Record mode label retains an appropriate on-accent foreground;
transport Stop remains danger red.

Manual Linux/Xvfb review on 2026-12-01 used the real Recorder widgets in a removed
temporary UI fixture: 22-channel active capture and playback, 22- and 8-channel
idle layouts, no audio interface, and 1280x800/900x640 windows with large targets
on/off. Waveforms in that fixture are illustrative; they do not establish real
audio-device timing or hardware acceptance. Flutter analysis, Linux debug build,
UI guard and integration inventory passed. The Rust workspace suite passed
(576 tests, 3 ignored). No frontend test suite was added.

## Recorder header hierarchy

The normal Recorder header has two persistent rows at wide and compact widths:
the shared shell navigation and one non-wrapping take/setup/transport/time/menu
row. The logo alone is Back. No parameter panel, separate track-count strip or
zoom-factor readout is shown. The second row never becomes a Column or Wrap.
At compact widths Audio setup becomes the labeled Setup button, Record becomes
an accessible red-dot control, and the take selector ellipsizes or hides. The
clock has a bounded readout slot so its position stays stable. Setup is primary
and Record is disabled until a real input interface is selected.

The take selector opens the library. The single trailing menu groups take,
view and snapshot actions. View commands request fit/zoom/follow from the timeline;
waveform enlargement is a shared display preference. Existing Ctrl/Cmd-scroll,
pinch and overview navigation remain. The ruler is timeline content directly
under the second bar. No visible plus/minus controls were reintroduced. Input
monitoring and take gain remain in Audio setup. Track-header width scales down
with available timeline width rather than consuming most of a phone viewport.

An Opus design critique of the rendered screenshots and official Ableton/REAPER
references informed this hierarchy. Manual Linux renders at 1280x800, 720x900
and a real 390x900 X display verified two header rows, a single-line take bar,
vertical control insets, title truncation and no overlap. Menu zoom, whole-take
fit and waveform enlargement were exercised at phone width. These are desktop
Flutter renders, not iOS simulator or hardware evidence. Real Windows/iOS,
recording/playback hardware and increased system text scale remain Testing needed.

## Shared bar sizing correction

ConsoleControlBar owns an unremovable 8 px vertical inset around its child and
uses a minimum height of the 44 px touch target plus both insets. It has no fixed
height; taller controls and wrapped rows make the bar grow. The shell toolbar and Recorder action bar use it; the separate timeline
control bar has been removed. Logo navigation is the
only back affordance. The shared UI guard rejects fixed assignments of the
AppDesign toolbar height tokens, including multiline ternary assignments; it
allows minimum heights. This prevents returning to the old sizing convention.

Recorder's primary controls are labeled Audio setup and Record/Stop, with the
clock in one non-wrapping row. Playback and take/library actions are in the take menu; seek/loop controls
appear only for active playback. The redundant setup reminder was removed. Input
channel mapping/naming and take gain remain in Audio setup. Actual Linux renders
at 1280x800 and 720x900 verified the inset around the zoom dropdown and action
buttons, no overlapping headers, and no extra back arrow. Increased system text
scale and real Windows/iOS touch behavior still require device verification.


## Dependency refresh and main integration

Integrated the monitoring, recorder, fader and desktop changes with the current
main branch, preserving its newer mixer layout and provider verification notes.
Direct Rust dependencies resolve to the current stable registry releases. The
monitor renderer now uses Rubato 5.1.0 with borrowed adapters over preallocated
planar buffers; no sample-buffer allocation was added to the render callback.

Flutter direct packages and the lockfile were refreshed against the pinned
Flutter 3.50.0 SDK. Four transitive updates remain constrained by the SDK or
upstream package constraints: cross_file, material_color_utilities, test_api and
xml. No dependency overrides were added. The website uses Astro 7 with its
explicit Markdown compatibility package; catalogue discovery now resolves the
repository script from the build working directory because bundled module URLs
are not stable source paths.

Linux and Windows-target workspace Clippy pass with warnings denied. Flutter
analysis, the UI guard, integration catalogue consistency, matrix unit checks and
website build pass. These checks do not establish physical ASIO/WASAPI behavior
or iOS simulator acceptance; those verification dispositions remain unchanged.
