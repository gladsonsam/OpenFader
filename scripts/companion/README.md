# OpenFader Companion module

Control your mixer from any device.

This native Companion connection spawns one installed `openfader-cli companion`
process, attaches to the existing local OpenFader host and follows its restarts.
It never starts a mixer engine. The CLI reads the private host descriptor as the
same OS user; the module configuration and Companion exports contain no token.
The executable path and optional descriptor *path* are local configuration.
On Windows the CLI uses the current user’s Known Folder API even if Companion
omits `LOCALAPPDATA` from the child environment.

## Install

Use Node 22.22 or later within the Node 22 line for this module's build tools:

```sh
cd scripts/companion
npm ci --ignore-scripts
npm test
npm run package
```

Import `openfader-local-1.1.0.tgz` in Companion's module management interface,
then add **OpenFader Local / Local host**. API 2.0 requires Companion 4.3+;
Verify the target Companion version before deployment. In the connection settings, choose
the full path of the installed `openfader-cli.exe`, normally beside OpenFader.
Start OpenFader as the same Windows user, then verify that host/mixer status
variables match the application. No bearer token should be entered anywhere.
The module uses the official `@companion-module/base` API and a compatible archive layout; it does not depend on generic shell-button connections.

The package script reproduces the official module-tools bundle layout using
esbuild and patched tar 8, then validates the manifest with the official base
validator. This keeps the repository's GPL-3.0-or-later license and avoids the
older official packager's vulnerable tar 7 dependency. The runtime dependency is
only module-base (and its own dependencies).

## Buttons and feedback

Actions include native snapshot 1/2/3 and arbitrary provider slot IDs, local
show/scene recall with a fade time, stopping a scene recall, explicit strip and mute-group states, conditional mute
switches, explicit input/return macros, recording start/stop, markers,
annotation listing, marked-section export and all existing recorder actions.
Use real stable keys from `openfader-cli list`, including return keys supplied
by that provider. The module assumes no input/return count or group membership.
Native snapshot numbering is the provider's numbering; groups start at one.

Add **Host stale or mixer disconnected** feedback to affected buttons. Add strip,
group or snapshot feedback to the matching action. Recording active feedback
works independently of a network mixer. Variables expose host/mixer status,
current snapshot, recorder transport, take ID, recorded frames, recorder-root
free bytes, additional configured drive capacity, last result, last error and the bounded last response (for marker lists and
export paths).
Feedback older than 3.5 seconds is unavailable; retained stale values never
light a live mute/snapshot/recording feedback. The module does not infer an
unsupported snapshot or unavailable recorder value.

Conditional toggles include the observed `expected_muted` state and an outer
request ID; the host checks the expectation before dispatch. Another external
controller can still race the host. An uncertain receipt stops a macro and is
never automatically retried. Explicit state macros validate every target before
the first mutation, execute sequentially and stop at the first failed receipt;
partial application remains possible and no rollback is claimed. Host instance
changes invalidate pending actions and stop remaining macro steps.

A press acts soon or not at all. While the host is away, starts again or answers
slowly, a press waits for up to 2 seconds and then ends with an error in
`last_error`. It never acts later when the host is back. The mixer may be silent
for up to a second more before a mute is given up. Reading the snapshots before a
native recall is not part of that time. Presses reach the mixer in the order in
which they were made, and no mute or fader waits for a recall: during a fade it
acts at once and stays. Only a press within a quarter of a second of the recall
counts as the same key. It follows the settings of the scene, or acts after a
second at the latest. A second recall is refused while a scene recall runs.
**Stop scene recall** ends one that a key or the CLI started and leaves the
levels where they are. It does not stop a recall of the app. A macro stops when one of its steps takes longer than
2 seconds. The time limit in the host needs a host, CLI and module that all have it.

Set capacity roots to a JSON array such as `["C:\\","D:\\"]` on Windows.
Only explicit drive roots are accepted there. A read-only PowerShell
`DriveInfo` query obtains available/total bytes. Missing drives report an error;
there is no cleanup, deletion or relocation action. An empty array disables
additional drive queries. Recorder storage free bytes come from its own host
state rather than an assumed C: or D: recording location.

Configure group labels, mute/unmute target arrays and recording channel indices
from the connected provider and selected audio interface. Keep installation
configuration in a private local file; verify inventory and routing before use.

## Live levels

Each strip or output with a level gets two variables. Their names use the stable
key with `/` replaced by `_`:

| Variable | Example | Value |
| --- | --- | --- |
| `level_<key>` | `level_ret_01` | dBFS, from -60 to 0 |
| `meter_<key>` | `meter_ret_01` | The same level from 0 (-60 dBFS) to 100 (0 dBFS) |

Silence and anything below -60 dBFS reads as -60 and 0. An unavailable level is an
empty string in both variables. That covers a disconnected mixer, a strip that
stops reporting, and a level older than one second. A variable is created when
its first level arrives and stays defined until the module restarts. A stereo
target shows its louder side. Levels update up to ten times a second.

To add a meter to a key in Companion 5, add a **Gauge** element, keep Minimum 0
and Maximum 100, and set **Value** to an expression. Replace `openfader` with the
name of your connection:

- One strip: `$(openfader:meter_ch_01)`
- The louder of two: `max($(openfader:meter_ret_01), $(openfader:meter_ret_02))`
- **Enabled**, to hide the bar without a level: `isNumber($(openfader:meter_ch_01))`

On this scale -18 dBFS is 70, -12 dBFS is 80 and -6 dBFS is 90, which are useful
color stops. Use `level_<key>` for text and conditions. Companion draws an empty
gauge value as 0, so a -60 to 0 gauge on `level_<key>` would show an unavailable
level as full.

The module reports levels where the connected provider measures them:

- **DL32S inputs** (`ch/NN`) are measured before the mute and fader. A muted
  channel still shows its signal.
- **DL32S returns** (`ret/NN`) use the mixer's Return IN meter, which is measured
  before the trim, mute and fader. A muted return still shows arriving sound.
  Confirmed on a DL32S with a test tone. A steady -144 dB means nothing is
  arriving, so check the return's input source.
- **Other mixers** differ by strip type. Check a muted strip before relying on it.

Levels need both this module version and a CLI that sends them. With an older
CLI, or an older module, everything else works and no level variables appear.

## Bridge contract

`openfader-cli companion` accepts and emits bounded newline-delimited JSON.
Feedback has `schema:"openfader.companion"`, `version:1`, `type:"feedback"`,
`instance_id`, `observed_at_ms`, `host`, `stale`, `mixer_connected`, `epoch`,
`link`, keyed `strips` and `mute_groups`, `caps`, `snapshots`, local library frames
and `recorder`. Unknown values remain null/absent, never model defaults. Strip
parameter authority is preserved separately from observed values. A live link
is not a general claim that every value has independent hardware readback.

A `levels` message has the same `schema`, `version` and `instance_id`, plus
`floor_db` and `levels`, an object of stable key to dBFS. It is sent every 100 ms
while any level is available, and holds only the latest values. A key that is
absent is unavailable. One message with empty `levels` follows the loss of every
level. Positional host meters are named from the strip list of the same mixer
connection, never from an assumed layout.

Requests are `{instance_id,request_id,operation,args}`. Operation names and typed
arguments match the MCP tools in `crates/cli/src/operations.rs`. The bridge
rejects old/absent host IDs, absent request IDs and administrative raw HTTP,
engine and host-shutdown operations. A `result` frame echoes both IDs and wraps
the host receipt. Duplicate IDs are replay-protected by the current host; that
protection ends when the host restarts. Do not reuse an old action against a new
host. Keep an uncertain ID for diagnosis instead of pressing again blindly.

The process holds one WebSocket session and refreshes engine and recorder state
with GET every 750 ms. Levels come from that session, so they do not wait for a
refresh.

Feedback has `clock_ms`, the clock of the host. A request may carry `made_ms`, the
time of its press on that clock. The host does not start one older than 2 seconds.

Section export configuration is `{"take_id":"take","channels":[0,1]}`.
Channels are explicit recording interface indices, starting at zero. The host
creates full-service MP3/tracks and every boundary section MP3/WAV/tracks,
retaining Off/unnamed/repeated labels. It chooses a unique transfers destination;
no export-format or label-dropping option is implied.

For the CLI restart, feedback and level integration tests (an isolated fake host,
no hardware), build `openfader-cli` and set `OPENFADER_CLI_TEST` to its absolute
executable path before `npm test`. Without that variable, only those optional
integration tests are skipped. The ordinary module tests still run.

The module requests only Companion’s child-process runtime permission, required
to launch the local CLI and read Windows drive capacity. If denied, the
connection stays editable with Insufficient permissions and does not retry
automatically. A CLI that cannot be started for another reason, for example
while OpenFader is updated, is tried again every 10 seconds. Package tests run the extracted bundle under Node 22 permission
mode both without permission and with flags derived from its manifest.

Bridge diagnostics expose PID, lifecycle, received line count, bounded stderr
byte count, and the last exit code/signal. Logs include only these generic
process facts and intentional stop reasons, never raw stderr or credentials.
