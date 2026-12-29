//! OpenFader local-host CLI. Direct-driver demo requires explicit --direct.
mod companion;
mod direct;
mod host;
mod input;
mod mcp;
mod operations;
use host::{Failure, Result};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};
const HELP: &str = "OpenFader — Control your mixer from any device

Usage: openfader-cli [options] <command>
       openfader-cli --mcp [--read-only] [--no-confirm] [--descriptor PATH] [--timeout-ms MS]
       openfader-cli --direct [direct-driver options] <command>

The default client attaches to an existing private local host. It never starts
an engine or selects a mixer. Start OpenFader or openfader-serve --desktop-host.

Commands:
  status                         all observed engine frames
  list                           current strip state, including stable keys
  watch [--meters]               JSON event lines; meters excluded by default
  command JSON|@FILE|-           any typed GUI engine command (one request)
  commands                       list typed engine command names
  companion                      continuous Companion NDJSON bridge (stdin requests)
  console                        persistent JSON-line command/event session
  api GET|POST /api/PATH [JSON|@FILE|-]  advanced local GUI HTTP API
  host status                    host, recorder and access configuration
  host shutdown                  stop existing host after recorder is idle
  connect DRIVER [ADDR]          explicitly connect the host to a mixer
  disconnect                     disconnect the host's mixer
  snapshot current               current native snapshot catalogue
  snapshot list                  refresh native snapshot catalogue
  snapshot history [JSON|@FILE|-] durable observed change history/cursor
  snapshot recall SLOT           recall native snapshot
  scene list                     refresh scene catalogue
  scene recall N [FADE_MS]        recall numbered scene
  scene recall SHOW NAME [FADE_MS] recall named scene in a show
  scene stop                     stop a recall started by a command or key
  scene save N NAME              save numbered scene
  scene save SHOW NAME           save named scene in a show
  mute TARGET on|off             explicit mute; use discovered stable keys
  mute TARGET toggle on|off      toggle guarded by expected current mute
  mute-group GROUP on|off        explicit one-based mute group
  mute-group GROUP toggle on|off toggle guarded by expected current mute
  fader TARGET VALUE             normalized value 0..1, provider law
  param TARGET FIELD JSON        set typed provider parameter
  recorder state|devices|takes   recorder state, interfaces or recordings
  recorder refresh-devices       rescan host audio interfaces
  recorder inspect JSON|@FILE|-   inspect {take_id:...} recording integrity
  recorder waveform JSON|@FILE|-  preview {take_id,start_frame,end_frame,buckets}
  recorder actions               list recorder actor action names
  recorder ACTION [JSON|@FILE|-]  any GUI recorder actor command
  recording start TAKE_ID [NAME] start recording on selected interface
  recording mark LABEL           add a durable recording marker
  recording annotations TAKE_ID  list take markers
  recording active-channels TAKE_ID JSON|@FILE|-  sampled channel analysis
  recording export-sections TAKE_ID JSON|@FILE|-  export marked sections
  recording stop                 finalize recording, retain monitoring
  recording stop-transport       stop recorder transport (record/playback)

Options (before or after command):
  --json                         compact machine-readable response
  --descriptor PATH              private local host descriptor override
  --timeout-ms MS                request timeout (default 10000)
  --request-id ID                command idempotency key (host lifetime)
  --mcp                          bounded stdio MCP with typed administrator tools
  --read-only                    MCP lists and accepts read-only tools only
  --confirm                      require a confirmation token for risky MCP tools (default)
  --no-confirm                   MCP executes without confirmation tokens
  --direct                       explicitly run the legacy direct-driver demo
  -h, --help                     this help (use --direct --help for demo)

Exit codes: 0 success, 2 usage/rejected, 3 unavailable/network,
4 uncertain outcome. Writes are never retried automatically. Reuse the same
request ID and identical arguments with the same host after an uncertain result.
Completed means engine completion; it does not establish hardware verification.
JSON input accepts an inline JSON value, @FILE, or - for bounded stdin (160 MiB).
Use console for locks, focus, subscriptions and gestures needing one client.
Console emits JSON lines only and sends no implicit hello. Send your own hello
with binary_meters:false for JSON telemetry; binary events are wrapped as hex.
Engine commands control shared host state. GUI-only local preferences are not
exposed by this CLI. Recorder file paths refer to the host computer.
Direct api POST bypasses the automation idempotency wrapper. Use the endpoint's
own request_id where supported; do not automatically retry uncertain writes.
";
struct Options {
    json: bool,
    mcp: bool,
    read_only: bool,
    confirm: bool,
    meters: bool,
    descriptor: PathBuf,
    timeout: Duration,
    request_id: String,
    words: Vec<String>,
}
fn options(argv: Vec<String>) -> Result<Options> {
    let mut out = Options {
        json: false,
        mcp: false,
        read_only: false,
        confirm: true,
        meters: false,
        descriptor: PathBuf::new(),
        timeout: Duration::from_secs(10),
        request_id: host::request_id()?,
        words: vec![],
    };
    let mut args = argv.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => out.json = true,
            "--mcp" => out.mcp = true,
            "--read-only" => out.read_only = true,
            "--confirm" => out.confirm = true,
            "--no-confirm" => out.confirm = false,
            "--meters" => out.meters = true,
            "--descriptor" => {
                out.descriptor = PathBuf::from(
                    args.next()
                        .ok_or_else(|| Failure::usage("--descriptor requires PATH."))?,
                )
            }
            "--timeout-ms" => {
                let ms: u64 = args
                    .next()
                    .ok_or_else(|| Failure::usage("--timeout-ms requires MS."))?
                    .parse()
                    .map_err(|_| Failure::usage("Invalid timeout."))?;
                if ms == 0 || ms > 3_600_000 {
                    return Err(Failure::usage("Timeout must be 1..3600000 ms."));
                }
                out.timeout = Duration::from_millis(ms);
            }
            "--request-id" => {
                out.request_id = args
                    .next()
                    .filter(|v| !v.is_empty() && v.len() <= 80)
                    .ok_or_else(|| Failure::usage("--request-id requires 1..80 bytes."))?;
            }
            _ if arg.starts_with("--") => {
                return Err(Failure::usage(format!("Unknown option {arg}. Use --help.")))
            }
            _ => out.words.push(arg),
        }
    }
    if out.descriptor.as_os_str().is_empty() {
        out.descriptor = host::default_descriptor()?;
    }
    if out.mcp && (!out.words.is_empty() || out.meters || out.json) {
        return Err(Failure::usage(
            "--mcp cannot be combined with commands, --meters or --json.",
        ));
    }
    if !out.mcp && (out.read_only || !out.confirm) {
        return Err(Failure::usage(
            "--read-only and --no-confirm apply only to --mcp.",
        ));
    }
    Ok(out)
}
fn boolean(s: &str) -> Result<bool> {
    match s {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        _ => Err(Failure::usage("Mute state must be on or off.")),
    }
}
fn integer(s: &str) -> Result<u64> {
    s.parse()
        .map_err(|_| Failure::usage("Expected a nonnegative integer."))
}
/// A take configuration object from `raw` with the command's take ID added.
fn take_config(take: &str, raw: &str, kind: &str) -> Result<Value> {
    let mut args = input::json(raw)?;
    let object = args
        .as_object_mut()
        .ok_or_else(|| Failure::usage(format!("{kind} configuration must be an object.")))?;
    if object.contains_key("take_id") {
        return Err(Failure::usage(
            "Supply take_id only as the command argument.",
        ));
    }
    object.insert("take_id".into(), json!(take));
    Ok(args)
}
fn parse(words: &[String]) -> Result<(String, Value)> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let (name, args) = match w.as_slice() {
        ["status"] => ("status", json!({})),
        ["command", raw] => ("engine_command", json!({"command":input::json(raw)?})),
        ["api", method, path] => ("local_api", json!({"method":method,"path":path})),
        ["api", method, path, body] => (
            "local_api",
            json!({"method":method,"path":path,"body":input::json(body)?}),
        ),
        ["host", "status"] => ("host_status", json!({})),
        ["host", "shutdown"] => ("host_shutdown", json!({})),
        ["list"] => ("list", json!({})),
        ["connect", driver] => ("connect", json!({"driver":driver})),
        ["connect", driver, addr] => ("connect", json!({"driver":driver,"addr":addr})),
        ["disconnect"] => ("disconnect", json!({})),
        ["snapshot", "current"] | ["snapshots"] => ("snapshots", json!({})),
        ["snapshot", "history"] => ("snapshot_history", json!({})),
        ["snapshot", "history", cursor] => {
            ("snapshot_history", json!({"cursor":input::json(cursor)?}))
        }
        ["snapshot", "list"] => ("snapshot_list", json!({})),
        ["snapshot", "recall", slot] => ("snapshot_recall", json!({"slot":integer(slot)?})),
        ["scene", "list"] | ["scenes"] => ("scenes", json!({})),
        ["scene", "recall", n] => match integer(n) {
            Ok(n) => ("scene_recall", json!({"n":n})),
            Err(_) => ("scene_recall", json!({"name":n})),
        },
        ["scene", "recall", first, second] => {
            if let Ok(n) = first.parse::<u64>() {
                ("scene_recall", json!({"n":n,"fade_ms":integer(second)?}))
            } else {
                ("scene_recall", json!({"show":first,"name":second}))
            }
        }
        ["scene", "recall", show, name, fade] => (
            "scene_recall",
            json!({"show":show,"name":name,"fade_ms":integer(fade)?}),
        ),
        ["scene", "stop"] => ("scene_recall_stop", json!({})),
        ["scene", "save", name] => ("scene_save", json!({"name":name})),
        ["scene", "save", first, name] => {
            if let Ok(n) = first.parse::<u64>() {
                ("scene_save", json!({"n":n,"name":name}))
            } else {
                ("scene_save", json!({"show":first,"name":name}))
            }
        }
        ["mute", target, muted] => ("mute", json!({"target":target,"muted":boolean(muted)?})),
        ["mute-group", group, muted] => (
            "mute_group",
            json!({"group":integer(group)?,"muted":boolean(muted)?}),
        ),
        ["fader", target, value] => {
            let n: f64 = value
                .parse()
                .map_err(|_| Failure::usage("Fader must be a number 0..1."))?;
            if !n.is_finite() {
                return Err(Failure::usage("Fader must be finite."));
            }
            ("fader", json!({"target":target,"value":n}))
        }
        ["param", target, field, value] => (
            "param",
            json!({"target":target,"field":field,"value":serde_json::from_str::<Value>(value).map_err(|_|Failure::usage("Parameter value must be JSON; quote text as a JSON string."))?}),
        ),
        ["recorder", "state"] => ("recorder_state", json!({})),
        ["recorder", "devices"] => ("recorder_devices", json!({})),
        ["recorder", "refresh-devices"] => ("recorder_refresh_devices", json!({})),
        ["recorder", "takes"] => ("recorder_takes", json!({})),
        ["recorder", "inspect", raw] => ("recorder_inspect", input::json(raw)?),
        ["recorder", "waveform", raw] => ("recorder_waveform", input::json(raw)?),
        ["recording", "mark", label] => ("recording_mark", json!({"label":label})),
        ["recording", "active-channels", take, config] => (
            "recording_analyze_channels",
            take_config(take, config, "Analysis")?,
        ),
        ["recording", "annotations", take] => ("recording_annotations", json!({"take_id":take})),
        ["recording", "export-sections", take, config] => (
            "recording_export_sections",
            take_config(take, config, "Export")?,
        ),
        ["mute", target, "toggle", expected] => (
            "mute_toggle",
            json!({"target":target,"expected_muted":boolean(expected)?}),
        ),
        ["mute-group", group, "toggle", expected] => (
            "mute_group_toggle",
            json!({"group":integer(group)?,"expected_muted":boolean(expected)?}),
        ),
        ["recording", "start", take] => ("recorder_start", json!({"take_id":take})),
        ["recording", "start", take, name] => {
            ("recorder_start", json!({"take_id":take,"name":name}))
        }
        ["recording", "stop"] => (
            "recorder_command",
            json!({"action":"stop_recording","args":{}}),
        ),
        ["recording", "stop-transport"] => ("recorder_command", json!({"action":"stop","args":{}})),
        ["recorder", action] => ("recorder_command", json!({"action":action,"args":{}})),
        ["recorder", action, args] => {
            let args = input::json(args)?;
            if !args.is_object() {
                return Err(Failure::usage("Recorder arguments must be an object."));
            }
            ("recorder_command", json!({"action":action,"args":args}))
        }
        _ => return Err(Failure::usage("Unknown command or arguments. Use --help.")),
    };
    operations::validate(name, &args)?;
    Ok((name.into(), args))
}
async fn run(argv: Vec<String>) -> Result<i32> {
    if argv.first().is_some_and(|s| s == "--direct") {
        direct::run(argv.into_iter().skip(1).collect())
            .await
            .map_err(|e| Failure::usage(format!("Direct-driver demo: {e}")))?;
        return Ok(0);
    }
    if argv == ["help"] || argv.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print!("{HELP}");
        return Ok(0);
    }
    let options = options(argv)?;
    if options.words == ["commands"] {
        println!(
            "{}",
            json!({"commands":openfader_engine::protocol::Cmd::known_tags()})
        );
        return Ok(0);
    }
    if options.words == ["recorder", "actions"] {
        println!("{}", json!({"actions":operations::RECORDER_ACTIONS}));
        return Ok(0);
    }
    if options.mcp {
        mcp::run(
            &options.descriptor,
            options.timeout,
            options.read_only,
            options.confirm,
        )
        .await?;
        return Ok(0);
    }
    if options.words == ["companion"] {
        companion::run(&options.descriptor, options.timeout).await?;
        return Ok(0);
    }
    let watching = options.words == ["watch"];
    let console = options.words == ["console"];
    if options.meters && !watching {
        return Err(Failure::usage("--meters applies to watch only."));
    }
    // Parse before touching credentials or the network.
    let command = if watching || console {
        None
    } else {
        Some(parse(&options.words)?)
    };
    let host = host::Host::discover(&options.descriptor, options.timeout).await?;
    if watching {
        host.watch(options.meters).await?;
        return Ok(0);
    }
    if console {
        host.console().await?;
        return Ok(0);
    }
    let (name, args) = command.unwrap();
    let value = operations::execute(&host, &name, args, options.request_id.as_str()).await?;
    if options.json {
        println!("{value}");
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&value).expect("JSON value")
        );
    }
    Ok(if value["status"] == "uncertain" {
        4
    } else if value.get("ok").is_some_and(|v| v != true) {
        2
    } else {
        0
    })
}
#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let machine = args.iter().any(|a| a == "--json") && !args.iter().any(|a| a == "--mcp");
    let code = match run(args).await {
        Ok(code) => code,
        Err(failure) => {
            if machine {
                println!(
                    "{}",
                    json!({"version":1,"ok":false,"status":failure.status(),"error":failure.message})
                );
            } else {
                eprintln!("{}", failure.message);
            }
            failure.code
        }
    };
    std::process::exit(code);
}
#[cfg(test)]
mod tests {
    use super::*;
    fn words(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn cli_writes_require_explicit_values() {
        assert!(parse(&words(&["mute", "ch/01", "toggle"])).is_err());
        assert!(parse(&words(&["fader", "ch/01", "NaN"])).is_err());
        assert!(parse(&words(&["connect"])).is_err());
        assert!(parse(&words(&["param", "rtn/01", "pan", "0.5"])).is_ok());
        assert!(parse(&words(&["scene", "save", "Show", "Name"])).is_ok());
    }
}
