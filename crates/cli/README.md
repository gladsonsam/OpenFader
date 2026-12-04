# OpenFader CLI and MCP

Control your mixer from any device.

`openfader-cli` controls the **existing local OpenFader host**, using the same
engine and recorder contracts as the desktop GUI. It does not start a second
mixer or silently select simulation. Run OpenFader first; keeping it in the tray
is sufficient. Companion and OpenFader should run as the same Windows user.

Desktop builds include the CLI beside the application executable. Build it from
source with `cargo build --locked -p openfader-cli`. The old direct-driver demo
remains available explicitly as `openfader-cli --direct --help`.

## Everyday commands

```sh
openfader-cli status --json
openfader-cli list --json
openfader-cli connect dl32s 192.0.2.10
openfader-cli snapshot current
openfader-cli snapshot list
openfader-cli snapshot recall 1 --timeout-ms 60000
openfader-cli scene list
openfader-cli scene save 1 "Sunday service"
openfader-cli scene recall 1
openfader-cli scene save "Sunday" "Sermon"
openfader-cli scene recall "Sunday" "Sermon" 400
openfader-cli mute ch/01 on
openfader-cli mute ch/01 off
openfader-cli mute-group 1 on
openfader-cli fader ch/01 0.75
openfader-cli param ch/01 pan 0
openfader-cli watch
```

The address above is a documentation example. Use the real mixer address.
Use `list` and `status` for actual stable strip keys, groups, parameter units,
options and ranges. Keys and channel counts differ between providers; do not
infer return indices, group membership or fader laws from another mixer.
Mute-group CLI numbers start at one; native snapshot IDs retain the provider's
numbering. Explicit on/off actions avoid the ambiguity of retrying a toggle.

Native snapshots belong to the mixer. OpenFader scenes belong to its local
library. Saving one does not save the other. Snapshot operations inspect the
provider's actual inventory and use its advertised read/recall operations and
guarded receipts. Unsupported operations remain unavailable. Hardware local
scene recalls report uncertainty because the existing engine does not prove
the complete recalled settings with independent readback.

`watch` prints newline-delimited engine events, excluding meter streams by
default (`--meters` includes them). Preserve `sync_epoch`, link state, native
inventory completeness and per-parameter authority when consuming feedback.
Retained values after disconnection are not live feedback. A native `current`
slot is the last observed recall, not proof that nobody edited the mixer later.
Snapshot events are available to external monitoring. Recording markers and
section exports use the recorder-owned annotation contract; see below.

## Complete engine and recorder access

The convenience commands cover common work. `command` exposes every typed
engine command used by the GUI, including routing, processing, presets,
libraries, solo, console controls and offline operations:

```sh
openfader-cli command '{"cmd":"info"}'
openfader-cli commands
openfader-cli command @operation.json
openfader-cli command - < operation.json
openfader-cli console
```

PowerShell and command-prompt quoting differ; `@operation.json` avoids shell
JSON escaping. The canonical command schema is `Cmd` in
[`protocol.rs`](../engine/src/protocol.rs). Provider guards, expected inventory,
revisions and epochs remain required for the corresponding commands. `status`
provides the current descriptors; native-library inspection can also be sent
through `command`. The API does not invent mappings or bypass engine validation.

One-shot commands detach their engine client after completion. Use `console`
for locks, focus, subscriptions, cancellation and gestures that depend on one
client identity. It is an authenticated, persistent WebSocket session: JSON
commands enter on stdin and engine events leave on stdout. Send `hello` to
request the full catalogue, just as GUI clients do. EOF or interruption ends
the session and releases that client's locks.

```sh
openfader-cli recorder devices
openfader-cli recorder actions
openfader-cli recorder refresh-devices
openfader-cli recorder state
openfader-cli recorder select_device @device.json
openfader-cli recording start sunday-001 "Sunday service"
openfader-cli recording stop
openfader-cli recording stop-transport
openfader-cli recorder takes
openfader-cli recorder load_take '{"take_id":"sunday-001"}'
openfader-cli recorder play
openfader-cli recorder pause
openfader-cli recorder export_take @export.json
openfader-cli recorder inspect @inspect.json
openfader-cli recorder waveform @waveform.json
```

`recording stop` finalizes the take while preserving an existing monitoring
stream. `recording stop-transport` invokes the GUI's terminal Stop operation,
including finalization and input teardown. Recording requires an actual usable
OS audio interface and supported channel layout/rate, independently of network
mixer availability. Starting a CLI recording does not grant another process
access to the same ASIO device.

`recorder ACTION [JSON|@FILE|-]` exposes the existing recorder command contract,
including device selection, monitoring, capture names, recovery, take gain,
playback, seek/loop, import/export and supported soundcheck transitions. Argument
shapes and validation are owned by
[`recorder.rs`](../serve/src/recorder.rs), not duplicated in the CLI.

`api GET|POST /api/... [JSON|@FILE|-]` accesses the existing authenticated local
HTTP contracts, including native/browser hosting, passwords and paired clients.
Only relative local API paths are accepted; credentials are not sent elsewhere.
For example, `api GET /api/remote/v1/status` observes hosting settings.
`host status` combines host, recorder and hosting status; `host shutdown`
checks stopped/live state before requesting shutdown.
The desktop GUI supervises its backend and may start a replacement after backend
shutdown. Quit the desktop tray application to stop that supervisor as well.
`api POST /api/recorder/v1/shutdown '{}'` requests host shutdown: first explicitly
stop/finalize recording and return to live. The host refuses unsafe shutdown;
this endpoint does not power off Windows. Direct `api` calls follow each
endpoint's own correlation/replay semantics; they do not acquire the automation
adapter's additional request cache. Presentation-only GUI state (window size,
theme, open panels and file-picker dialogs) is not an engine or recorder API.

## Companion on Windows

Start OpenFader in the tray at sign-in. Install the native module from
[`scripts/companion`](../../scripts/companion/README.md) for continuous button
feedback, stale/disconnected indicators and typed actions. Configure the installed
CLI executable path; local discovery reads the current host port and credential.
Do not copy the private host token into Companion configuration or exports.
The repository provides the module source and build; deploying it does not
change or verify the church's existing configuration.

For church migration, verify native snapshots 1–3, actual microphone/return keys
and named mute-group membership against the real desk. Rehearse actions and
feedback before replacing the corresponding HA buttons. No hardware acceptance
is inferred from simulation or an available command.

## MCP

Run `openfader-cli --mcp` as a stdio MCP server. Example client configuration:

```json
{
  "mcpServers": {
    "openfader": {
      "command": "C:\\Users\\YOUR_USER\\AppData\\Local\\Programs\\OpenFader\\openfader-cli.exe",
      "args": ["--mcp", "--timeout-ms", "60000"]
    }
  }
}
```

Tools cover status, strips, native snapshots, local scenes, controls and the
recorder, plus advanced typed engine/recorder commands. Mutation tools have
side-effect annotations. Protocol messages alone use stdout; no shell execution
or automatic mixer selection is provided. The client and OpenFader host must
share the user account that owns the protected descriptor.

## Receipts, timeouts and authentication

Exit codes are `0` success, `2` invalid/rejected, `3` unavailable/transport
failure and `4` uncertain. JSON output preserves receipt status and request ID.
`completed` acknowledges engine/recorder command completion; it does not prove
physical hardware behavior. Native `confirmed` receipts preserve the provider's
specific confirmation limits. A timeout does not cancel an operation already
owned by the host, and writes are never automatically retried.

Use `--request-id ID` (1–80 bytes) for a recoverable automation request. Repeating
the same ID with exactly the same action/arguments returns its original or
pending outcome; conflicting arguments reject. After uncertainty, inspect state
and retrieve that ID, rather than creating a new ID to repeat the action. The
host retains up to 4096 request records within a 512 MiB serialized cache budget,
without eviction, until it exits; it
rejects new IDs when full. Replay protection does not survive host restart.
MCP tools accept an optional `request_id` for the same purpose.
Inline, file, stdin and MCP JSON are bounded at 160 MiB to accommodate the
engine's existing native archive transfers, including JSON byte arrays. Provider
file-size limits still apply. Use files rather than command-line arguments for
large inputs. A full result cache reports uncertainty instead of claiming a
replayable success without retaining the result.

The authenticated local routes are `GET /api/automation/v1/state` and
`POST /api/automation/v1/command` with
`{"request_id":"...","action":"...","args":{}}`. An optional `expected_epoch`
precondition rejects a changed mixer session. They are not published on the
remote native/browser listeners. Full engine access uses action `engine` and
`args.command`; convenience actions are visible in
[`automation.rs`](../serve/src/automation.rs).

Host discovery validates private ownership/permissions, literal loopback URL and
host instance identity. Windows descriptors live at
`%LOCALAPPDATA%\OpenFader\Recorder\host.json`; recording storage defaults to
`%APPDATA%\OpenFader\Recorder`. On Linux the descriptor uses
`$XDG_DATA_HOME/OpenFader/Recorder` or `~/.local/share/OpenFader/Recorder`; on macOS
it uses `~/Library/Application Support/OpenFader/Recorder`. `--descriptor PATH`
supports an explicitly selected private descriptor; do not publish its token.
Windows resolves Local AppData through the current user's Known Folder API,
including when Companion omits `LOCALAPPDATA` from its child-process environment.

## Church migration acceptance still required

The Windows rehearsal used a private application copy and the native module in
Companion 5.1.3. It exercised actual DL32S snapshot, mute, recording, feedback,
restart, recovery and export paths. The installed release application remains
unchanged and has no CLI yet. Release deployment and migration of the existing
HA-backed controls remain separate steps. See the
[rehearsal record](../../scripts/companion/acceptance/Windows-rehearsal-2026-12-04.md)
for evidence and the remaining acceptance limits.

Current feedback contracts:

| Information | Current source and limits |
| --- | --- |
| Host identity | Protected descriptor and `/api/recorder/v1/host`: `version`, `instance_id`; host restart changes identity. Never publish the descriptor token. |
| Mixer identity/freshness | Last `caps.driver`, `info`, `link.state` and `sync_epoch.epoch` in `status`/`watch`; per-value `authority` where emitted. Host `status:ready` alone is not a live mixer indication. |
| Native change history | `snapshot history [CURSOR_JSON]` returns source-bound sequence events with immutable first-frame-byte host-ingress timestamps, source start, baseline and explicit gaps. The recording service persists consumed observations before advancing cursors. No mixer-side timestamp or physical ADC timing is fabricated. |
| Native snapshot | `snapshot current` returns provider inventory, including actual `slots` (`slot`, `name`), `current` where available, completeness and limitations. `native_snapshots` events carry `driver`, `epoch`, `status`, `slots`, `current`; they have no durable event ID or change timestamp. Providers differ; do not infer support from that legacy event alone. |
| Input/return mute | `state.strips[]`: `ch`, actual stable `key`, `name`, `muted`; retained display values alone are not fresh readback proof. |
| Mute groups | `mute_group`: zero-based `group`, `muted`, `key`; `mute_group_name` and `mute_group_assign` supply reported labels/membership. CLI group numbers are one-based. These frames do not supply independent authority proofs. |
| Recorder | `recorder state`: `selected_take_id`, `selected_device_id`, `transport`, `sample_rate`, `recorded_frames`, `position_frames`, `error`, plus `input_mode`, `capture_error`, `control_error`, `soundcheck_pending`, `monitor_pending`, `disk_free_bytes`, `disk_space_error` when available. Treat absent/null fields as unknown. |
| Saved take | `recorder takes`: `takes[].id`, `manifest.sample_rate`, `channels`, `frames`, `complete`, `segments[]`; duration can be derived from frames/rate. New takes expose a persisted `recording_clock` with callback-observed sample zero (OS monotonic and UTC), captured and durable `committed_frames`; driver/ADC latency remains unknown. `take_storage_bytes` is a measured logical file-size sum for `take_storage_id`, with an explicit scan error when unavailable. |
| Stop/finalization | Await the correlated recorder command response and inspect `ok`/errors and take completeness. The automation envelope's `completed` adds no stronger filesystem guarantee than the owning recorder's result. Physical flush/finalization and monitor continuity require the target-device rehearsal. Await host shutdown separately. |

The church's current group mapping is reported as 1 All Vocals, 2 FX and 3
Instruments; validate actual provider names and membership before use. Existing
buttons are toggles. The conditional CLI/MCP toggle contract checks the supplied
expected state inside the serialized host operation before dispatch. It does
not guarantee mixer-wide atomicity against iPad or physical desk control;
uncertain results require inspection before any new action.

Preserve the existing microphone macro asymmetry: it reads inputs 1–6, its
unmute branch turns all six off, and its mute branch turns 1, 2, 4, 5 and 6 on,
leaving input 3 out. Resolve the actual return 1/2 keys from the connected
provider. Native snapshot 1/2/3 and optional live/soundcheck snapshots require
actual slot/show identity verification; the latter configuration uses 0 to
disable the action and must not confuse that sentinel with a native slot.

Legacy recording segmentation remains in service pending target-PC acceptance of the implemented durable
history of every snapshot change (including iPad changes), stable event identity,
host-ingress timing bound to the recording take/sample clock, reconnect replay
and deduplication across consumer restarts. A fresh poll time must not be used as
the historical change time. It must ignore pre-recording/offline observations
and preserve snapshot slot plus verbatim name. The current legacy record is
`{t,label,snapshot,changed,source:"snapshot"}` with take-relative seconds in `t`.
Standalone worship/sermon/notices/prayer markers now use `recording mark`. The durable annotation service journals source observations and manual actions, maps ingress monotonic observations to the callback sample clock, and replays pending events after consumer restart. It detects source gaps and uncertain capture recovery and refuses complete segmentation exports where coverage is unknown. Off/unnamed boundaries, repeated labels, full-service/section MP3 exports
and explicit active-channel multitrack exports are implemented by `recording export-sections`; they require end-to-end acceptance and are not provided by `watch` alone.

Before replacing HA controls, rehearse same-user discovery and missing-host
refusal, native recalls and iPad feedback, explicit mutes and group behavior,
stale/disconnected feedback, ASIO start/stop/finalization/recovery, playable
files, monitor continuity, soundcheck return-to-live, cold sign-in and orderly
shutdown during recording. Keep C: OpenFader and D: OBS/legacy storage capacity
visible, with deliberate cleanup and no silent recording deletion. Existing
church HA controls and recording/shutdown scripts stay in service until the
replacement passes these checks.

## Native Companion bridge and recording markers

The loadable native module, installation steps, feedback schema and optional
church mapping worksheet are in [`scripts/companion`](../../scripts/companion/README.md).
Run `openfader-cli companion` for continuous NDJSON feedback and typed action input.
It discovers credentials privately, binds actions to the current host instance,
reattaches after a host restart, and never replays pending mutations. Status GET
refreshes do not consume mutation-cache entries.

```sh
openfader-cli recording mark "Sermon"
openfader-cli recording annotations sunday-001
openfader-cli recording active-channels sunday-001 @analysis.json
openfader-cli recording export-sections sunday-001 @sections.json
openfader-cli mute ch/01 toggle on
openfader-cli mute-group 1 toggle off
```

The final on/off argument for a toggle is the expected current mute state. A
changed state rejects the operation before dispatch. An external desk controller
can still race; uncertain results require inspection and are never retried with
a new ID. MCP exposes equivalent typed `mute_toggle`, `mute_group_toggle`,
`recording_mark`, `recording_annotations` and `recording_export_sections` tools.

Section exports accept explicit nonempty zero-based recording channel indices:
`{"channels":[0,1,2],"mix_channels":[0,1]}` exports those raw tracks while
mixing only channels 0 and 1 into MP3. Omitting `mix_channels` uses `channels`
for both. Alternatively, `{"mix_channels":[30,31],"active_threshold_dbfs":-75}`
selects raw tracks using measured sample windows and always includes the
explicit mix channels. These example indices require a take with enough
channels; they do not establish a mixer bus mapping.

`active-channels` accepts `{"threshold_dbfs":-75,"always_include":[30,31]}`.
Analysis reads one-second windows every twenty seconds at the take's actual
sample rate and returns sampled peaks and exact windows. Activity outside those
windows is unknown. Analysis and section exports require stopped transport and
a finalized take; neither deletes source recordings.

The recorder exports full-service and every marked section as MP3/WAV and
tracks under a new transfers destination; Off/unnamed/repeated boundaries remain
intact. Recorder validation owns all marker selection and file rules.
Recorder channels are host audio channels, independent of network mixer keys.
