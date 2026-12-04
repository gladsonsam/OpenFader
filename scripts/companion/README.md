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

Import `openfader-local-1.0.0.tgz` in Companion's module management interface,
then add **OpenFader Local / Local host**. API 2.0 requires Companion 4.3+;
Companion 5.1.3 is the intended church host. In the connection settings, choose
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
show/scene recall, explicit strip and mute-group states, conditional mute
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

Set capacity roots to a JSON array such as `["C:\\","D:\\"]` on Windows.
Only explicit drive roots are accepted there. A read-only PowerShell
`DriveInfo` query obtains available/total bytes. Missing drives report an error;
there is no cleanup, deletion or relocation action. An empty array disables
additional drive queries. Recorder storage free bytes come from its own host
state rather than an assumed C: or D: recording location.

`church.example.json` is an optional mapping worksheet, marked **Testing needed**.
It records the proposed group labels and asymmetric microphone macro; it is not
a live Companion configuration or evidence of verified mixer membership. Copy
its explicit target arrays into separate mute/unmute macro buttons only after
checking the actual inventory. Configure FX returns separately from real keys.
No church settings are changed by installing or testing this source.

## Bridge contract

`openfader-cli companion` accepts and emits bounded newline-delimited JSON.
Feedback has `schema:"openfader.companion"`, `version:1`, `type:"feedback"`,
`instance_id`, `observed_at_ms`, `host`, `stale`, `mixer_connected`, `epoch`,
`link`, keyed `strips` and `mute_groups`, `caps`, `snapshots`, local library frames
and `recorder`. Unknown values remain null/absent, never model defaults. Strip
parameter authority is preserved separately from observed values. A live link
is not a general claim that every value has independent hardware readback.

Requests are `{instance_id,request_id,operation,args}`. Operation names and typed
arguments match the MCP tools in `crates/cli/src/operations.rs`. The bridge
rejects old/absent host IDs, absent request IDs and administrative raw HTTP,
engine and host-shutdown operations. A `result` frame echoes both IDs and wraps
the host receipt. Duplicate IDs are replay-protected by the current host; that
protection ends when the host restarts. Do not reuse an old action against a new
host. Keep an uncertain ID for diagnosis instead of pressing again blindly.

The process holds one WebSocket session and refreshes engine and recorder state
with GET every 750 ms. Polling does not spend the 4096 mutation receipt budget.

Section export configuration is `{"take_id":"take","channels":[0,1]}`.
Channels are explicit recording interface indices, starting at zero. The host
creates full-service MP3/tracks and every boundary section MP3/WAV/tracks,
retaining Off/unnamed/repeated labels. It chooses a unique transfers destination;
no export-format or label-dropping option is implied.

For the CLI restart/feedback protocol integration test (an isolated fake host,
no hardware), build `openfader-cli` and set `OPENFADER_CLI_TEST` to its absolute
executable path before `npm test`. Without that variable, only that optional
integration test is skipped. The ordinary module tests still run.

The module requests only Companion’s child-process runtime permission, required
to launch the local CLI and read Windows drive capacity. If denied, the
connection stays editable with Insufficient permissions and does not retry
automatically. Package tests run the extracted bundle under Node 22 permission
mode both without permission and with flags derived from its manifest.

Bridge diagnostics expose PID, lifecycle, received line count, bounded stderr
byte count, and the last exit code/signal. Logs include only these generic
process facts and intentional stop reasons, never raw stderr or credentials.
