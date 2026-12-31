# Recorder API v1

The authenticated desktop recorder host runs on macOS, Windows and Linux. Audio recording and manual playback use an OS-supported interface independent of the network mixer. A compatible driver and supported interface layout are required; Windows currently uses ASIO, macOS CoreAudio and Linux ALSA. Layouts support at most 64 channels and a soundcheck requires the take and interface sample rates to match. Physical devices and mixers have not all been tested.

All responses are JSON. `GET /api/recorder/v1/state` reports `input_mode`, `transport`, `selected_device_id`, `selected_take_id`, telemetry and `capabilities`. `manual_routing` is true while the persistent manual-routing marker exists. `input_mode` is `soundcheck` while a manual playback helper is open and `manual_recovery_required` after it closes or the host restarts. `GET /devices` asynchronously scans interfaces; `POST /devices/refresh` starts a refresh and needs full access. `GET /takes` lists takes; its `revision` equals `takes_revision` in the state until a take is added, changed or removed. While a take is imported or exported, `transfer` in the state holds `action`, `take_id`, `done_bytes`, `total_bytes` and `waiting`; a recording or playback has the disk first.

`POST /command` accepts `{ "request_id": string, "action": string, "args": object }`. Request IDs replay their result within the same host process. `select_device` takes `device_id`, `start_recording` takes `take_id` and an optional `name` (trimmed, 1–120 characters and at most 512 bytes, without control characters), `seek` takes `position_frames`, and `set_loop` takes `start_frame`, `end_frame`, and `enabled`; while a take is loaded, the state repeats the last one as `loop_range`. `set_track_mix` takes `take_id`, `muted` and/or `solo`, and `track` counted from zero, or no `track` for all of them; the state lists the result under `track_mix`, and it lasts until the host quits. `play`, `pause`, and `stop` operate on the active transport. Import/export uses local staging with `take_id`, `transfer_name` and `format` (`wav`, `native`, or `tracks`, and `mix` for an export); tracks folders currently require the OpenFader export manifest. An export as `tracks` or `mix` takes an optional `start_frame` and `end_frame` (exclusive) for a part of the take, and `mix` an optional `tracks` with the tracks to hear, counted from zero. `capabilities.export_part` says whether the host knows them. With `split` set to `true`, an export of the whole take as `tracks` or `mix` is a folder with one part per marker, named after its number and label, and `00 Start` for what comes before the first; `capabilities.export_split` says whether the host knows it. `rename_take` takes `take_id` and `name`, while stopped. A recording that ends by itself is saved by the recorder; `capture_error` then says `take saved`, or `recover take` when `recover_take` is still needed. `cancel_transfer` ends the running import or export, with an optional `take_id` only the one of that take; what was written so far is removed, and the command that started it answers `transfer cancelled`.

`recover_take` is available only to the local desktop administrator. It takes `{ "take_id": string, "confirm": true }` and requires recording and playback to be stopped. Recovery validates the checkpoint and segments, then truncates uncheckpointed audio and marks the take complete. Playback helpers must release the recorder playback lock before recovery can proceed. The action does not require a network mixer.

`enter_manual_soundcheck` takes `{ "take_id": string, "expected_device_id": string, "routing_confirmed": true, "output_mapping": [integer|null, ...] }`. The zero-based array contains one entry per take track; null means unassigned/silent. Assigned outputs must be unique, within the selected interface's current output layout, and at least one track must be assigned. The host verifies the expected device, rate, layout, complete take and confirmation again before playback. This mode never accesses mixer routing or recalls a snapshot. The user must route mixer inputs to interface returns before confirming. A persistent marker is written before output starts and survives failure or restart.

`listen_take` takes `{ "take_id": string, "expected_device_id": string }` and plays all tracks at equal level on the first two outputs of the selected interface, converted to its sample rate. It needs no mixer, sends nothing to one and writes no marker. The level goes down when the sum would exceed full scale, as in the exported stereo mix, and stays there. The state has `listening: true` meanwhile and `sample_rate` is that of the take. `play`, `pause`, `seek`, `set_loop`, `stop` and `set_track_mix` work as in a soundcheck. `return_live` ends it, and so does `start_recording`. `capabilities.listen` says whether the host knows it. `listen_take`, `enter_manual_soundcheck` and `enter_soundcheck` take an optional `start_frame` inside the take, where playback begins; `capabilities.start_at` says whether the host knows it. `needs_asio` is true where only interfaces with an ASIO driver are found.

`POST /mix` takes `{ "take_id": string, "skip": [integer], "roles": { "<track>": role } }` and makes a mix of a finished take with what a mixer has: per track a role, filters, gate, compressor, `level_db`, `pan` and the sends to one reverb and one delay. `skip` names tracks to leave alone and `roles` corrects a guess; `sure` is false where the role is one. `skipped` is `silent`, `left` or `main_mix` for tracks that are not part of it. More than one track can be `lead_vocal` when the lead changes. Two fields are optional: `leads` lists `{ track, start_frame, end_frame }` for who leads when, to within about half a minute, and `low` on a track says why a mic is not brought up, `hardly_used`, `left_out` of the recorded main mix, or `noise`. Thresholds are in dBFS of the recorded signal and levels relative to it. It needs the same access as `/check`, runs one at a time and ends when a recording starts. `listen_take` takes the reply as `mix` and plays it, and `set_mix` with `on` compares it at equal loudness with the sound before: the recorded main mix, or the plain sum of the tracks when there is none. `mix_limited` in the state says how much of the time the safety limiter worked and by how much. `capabilities.build_mix` says whether the host knows all this.

`stop_manual_output` closes and reaps the playback helper while retaining the marker. After restart it checks a process-held playback lock; if a prior helper remains alive, recovery stays blocked until it exits. The helper validates its session nonce under the same lock before initializing audio, so a delayed helper cannot start after recovery. Only after physically restoring live inputs may the user call `return_manual_live` with `{ "routing_restored": true }`; it requires output closed and clears the marker. Pending manual recovery blocks recording, fresh soundcheck and host shutdown. It does not require a mixer network connection. `enter_soundcheck` and `return_live` are separate automatic operations that require a verified provider routing profile and preserve their journal/recovery protections. Unverified physical routing is not enabled. Native snapshot links are optional UI preferences and recall is separately confirmed against the current provider.

## Remembered capture setup

The host stores the selected interface and confirmed input labels in `audio-device.json`. On device scan it restores selection only when ID, input/output counts and sample rate all match. State includes `device_restore_reason` when setup needs review, and `capture_channel_names` for the selected descriptor.

`set_capture_channel_names` accepts `{device_id, channel_names}` only while stopped and in live mode. The ID must match selection and the list must contain exactly one bounded nonempty label for every input. These labels describe a user-confirmed mapping; they do not write mixer routing or establish a physical association with a network mixer. `start_recording` accepts an optional `channel_names` override; otherwise it uses confirmed host labels. Capture validates the labels against the prepared stream and stores them in the initial manifest. Native, WAV and mono-track transfers preserve channel names through their existing formats.

Playback never implicitly recalls snapshots. Automatic entry and return continue to validate the provider's routing profile and journal. Only routing selectors are restored; EQ, dynamics and fader changes made during soundcheck remain in the mixer. Manual playback still requires explicit physical routing confirmation each time it is entered after returning to live.

## Recordings folder

New takes go to one folder. `recordings` in the state holds its `folder`,
`default` (no other was chosen), `fixed` (named by the host's environment) and
`problem`, a sentence that says why nothing can be recorded there now, or
`null`. `disk_free_bytes` is the free space of this folder.
`set_recordings_folder` with `{"folder": "/full/path"}` chooses an existing
folder, and `{"folder": null}` goes back to the default. It needs the local
desktop administrator and a stopped recorder. The variable
`OPENFADER_RECORDINGS_DIR` or `openfader-serve --recordings DIR` names the
folder instead; the command is refused then.

A folder that the system reports as a network share cannot be chosen, because
it can stop answering during a recording. The variable is not checked.

`/takes` also returns `away`: the takes that were last seen in a folder that is
not there now, with the part of the manifest that a list needs. They cannot be
used. The host keeps them in `recordings-seen.json`. A disk that does not answer
within a few seconds shows as `problem`, and commands that need it are refused
until it answers; Stop is not. This is the disk for new takes. Takes on another
disk that does not answer are listed as `away` until it does.

Settings, locks and journals stay in the data folder. The folders that were
used are kept in `recordings-folder.json`, and takes are looked for in all of
them. Nothing is moved. A chosen folder holds the file `.openfader-recordings`.
Without it the folder counts as not there, because an empty folder can have the
path of a disk that is not connected. After replacing the disk, choose the
folder again or create that file. The host never records in another folder
instead.

## Plugins and live inserts

Plugins run on the recorder computer, in processes of their own
(`openfader-plugin-host`). `GET /plugins` describes the plugins that are loaded,
for one take or for the live inputs. `available` is false where that program is
missing, for example in the container. `POST /plugins/command` takes
`{"action": string, ...}` and answers `{"ok", "error", "state"}`. The actions are
in `src/plugins/mod.rs`. Remote devices get `available: false` with a `reason`,
and every command is refused for them.

Nothing is loaded before somebody opens a rack or plays something: `scope` is
null until then, and `scope` as a command opens one. A take is refused while
live inserts run. `racks` names the channels with plugins in every saved rack.
`folders` lists where plugins are looked for; `set_folders` replaces those that
the user added. `copy_chain` puts the plugins of a chain on other channels.

`inserts` in the recorder state describes the live inserts: an input, through
its plugins, to an output of the same interface. These are actions of
`POST /command`, with inputs and outputs counted from zero:

- `arm_insert` with `input`, `output`, `level_db` (-60 to 0) and
  `confirmed: true`, which means that a person has just agreed to this routing.
  The host does not check the routing of the mixer. The first one cannot be
  turned on during a recording. Refused for remote devices.
  Input monitoring goes on beside it, unless its output seems to be this
  interface, going by the names (`monitor.output_name`).
  With `mixer: true` instead of `output` and `level_db`, the mixer is switched
  too: the channels with this input play the return, where the driver knows how.
  `inserts.mixer` says whether it is `available`, which `inputs` are switched
  and what went wrong. They get their own input back before the insert is turned
  off, when it stops by itself, and at the next start after a crash.
- `set_insert_level` with `input` and `level_db`.
- `disarm_insert` with `input`.
- `inserts_off` turns all off at once. Every connected device may send it; the
  others need full access. The automation API refuses `arm_insert` and
  `set_insert_level`.

Nothing turns on again by itself, and nothing about them is saved. Recordings
hold the input without plugins.

The files are in `plugins/` in the data folder. They are not part of the takes.
An `export_take` with `format: "native"` also holds the plugins of the take and
their settings. `note` in the answer names plugins whose settings could not be
saved now.

## Desktop lifecycle contract

`openfader-serve --desktop-host` creates a per-user locked descriptor with a random token and loopback endpoint. On macOS it lives under `~/Library/Application Support/OpenFader/Recorder`; on Linux under `$XDG_DATA_HOME/OpenFader/Recorder` or `~/.local/share/OpenFader/Recorder`; on Windows the bootstrap uses `%LOCALAPPDATA%`. The client verifies owner-only permissions and instance identity before attaching. Recorder requests require `Authorization: Bearer <token>`. Authenticated `POST /shutdown` succeeds only when recording and routing recovery are inactive. A stale descriptor does not authorize terminating another process.

## Waveform peaks contract

Authenticated `POST /api/recorder/v1/waveform` accepts JSON
`{"take_id":"...","start_frame":0,"end_frame":48000,"buckets":512}`.
The interval is half-open `[start_frame,end_frame)`. `take_id` is a single
component. Requests are bounded to at most 1,000,000 frames and 2,048 buckets;
`1 <= buckets <= end_frame-start_frame`. Responses are
`{"take_id":"...","start_frame":0,"end_frame":48000,"buckets":512,
"channels":[[[min,max],...],...]}` with one channel array per take track (1–64). Each bucket
covers consecutive frames partitioned by integer boundaries across the requested
range. Min/max are normalized signed 24-bit sample values in `[-1,1]`, computed
from actual stored samples. A missing, incomplete, corrupt, or out-of-range take
returns an error, never synthetic peaks. The endpoint is read-only and does not
use the audio callback or send raw audio samples. Clients request only their
visible range and should discard stale responses when zooming or changing takes.
With `"packed":true` each channel is a base64 string instead: signed 16-bit
little-endian pairs of min and max, where 32767 is full scale.
Bounded concurrency may return HTTP 503; clients can retry.

During capture, `state.live_peaks` is an array of normalized absolute peak
values from the latest batch processed by the capture writer. It is `null`
before the first batch, on capture failure or while input frames have stalled.
Outside a take, while an input stream is open and running (setup metering,
monitoring, or between takes), it carries each input's peak hold from the
capture callback, decaying with a 0.3 s time constant. It is `null` when no
input stream runs or the stream has failed. These are lightweight transient
meters, not waveform history.

`input_meter` with `{"enabled":true}` opens the selected interface's input for
these meters without recording or producing output, and holds it for 10 s;
clients repeat the request while the levels are visible and send
`{"enabled":false}` when done. It reuses an input that is already open. The
meter never counts as active capture: any device, transport, monitor or
soundcheck command closes it first, and it is refused while transport is
active or outside live mode.

`state.capture_warning` is `null` during normal operation. While recording, an
advisory object may report `kind` of `no_frames` after three seconds without a
nonempty input callback, `digital_zero` after five seconds of exact zeros on
every channel, or `low_level` with `below_dbfs` after five seconds below that
peak level across all channels. These advisories clear when the signal returns.
They neither infer OS permissions nor stop recording.

`state.recording_reason` explains an unavailable recording capability.
`state.capture_error` carries helper and finalization failures. A failed
finalization returns `ok: false` even when the helper stopped successfully.

### Windows build prerequisites

Use an x64 Visual Studio developer shell with the MSVC C++ toolchain, Rust
stable (`x86_64-pc-windows-msvc`), Flutter 3.47.7, and LLVM's `libclang.dll`.
Obtain the ASIO SDK from [Steinberg](https://www.steinberg.net/asiosdk), review
its license, and set `CPAL_ASIO_DIR` to the extracted SDK root and
`LIBCLANG_PATH` to the LLVM bin directory. Steinberg offers GPLv3 licensing
for ASIO ([announcement](https://ocl-steinberg-live.steinberg.net/_storage/asset/808575/storage/master/Press%20Release%20-%202025-10-15%20-%20OBS%20Partnership-%20EN.pdf));
verify the license included with the SDK you use. CPAL is pinned to 0.17.3.
Run `scripts/build-windows.ps1` from PowerShell. It requires a provisioned SDK
and does not download one. The Windows desktop host uses an owner-restricted descriptor and ACL.

### Local signed macOS debug build

From the repository root, set `SIGNING_IDENTITY` to a local development signing identity, then run:

```sh
(cd app && ~/flutter-3.47/bin/flutter build macos --debug)
APP=app/build/macos/Build/Products/Debug/OpenFader.app
for f in "$APP"/Contents/Frameworks/*.framework "$APP"/Contents/Frameworks/*.dylib "$APP"/Contents/MacOS/*.dylib; do
  codesign --force --sign "$SIGNING_IDENTITY" --options runtime "$f"
done
for f in "$APP"/Contents/MacOS/openfader-serve "$APP"/Contents/MacOS/openfader-capture-helper; do
  codesign --force --sign "$SIGNING_IDENTITY" --options runtime --entitlements app/macos/Runner/Host.entitlements "$f"
done
codesign --force --sign "$SIGNING_IDENTITY" --options runtime --entitlements app/macos/Runner/DebugProfile.entitlements "$APP"
codesign --verify --deep --strict "$APP"
```

Sign the outer app without `--deep` so the helper's host entitlements are preserved.

Windows CI runs on GitHub's `windows-2022` image through its configured manual and release workflows. It downloads Steinberg's official ASIO SDK 2.3.4 archive,
checks its SHA-256, and installs LLVM 18.1.8 through Chocolatey before running
locked workspace checks, Clippy and tests (including the Windows descriptor ACL
test), then builds the Flutter Windows release bundle and checks its host,
helper and bridge files. The SDK is GPLv3; review Steinberg's license and
trademark terms when distributing. The build job does not exercise an ASIO
driver, device capture, or Windows desktop interaction; those require native
Windows runtime testing.
