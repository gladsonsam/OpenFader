//! openfader-serve: headless run-anywhere server.
//!
//! Serves the static `ui/` directory over HTTP plus a WebSocket mixer API
//! on one port, backed by any `openfader-core` driver (sim default).
//!
//! Browsers cannot speak UDP/OSC, so hardware mixers need
//! this bridge on the LAN: the browser talks WebSocket to `openfader-serve`,
//! which translates to mixer UDP on the server side.

use std::{net::SocketAddr, path::PathBuf};

mod desktop;

use openfader_serve::ServeOptions;

const HELP: &str = "\
Usage: openfader-serve [--port PORT] [--bind ADDR] [--driver sim|xair|x32|dl32s|wing]
                     [--preset generic|demo|xr18|dl32s|studio] [--addr IP] [--static-dir DIR]
                     [--data-dir DIR] [--recordings DIR] [--poll-inflight N]

Options:
  --sim-only      Disable hardware connections and LAN discovery
  --port <n>       HTTP+WS port (default 8080)
  --bind <addr>    bind address (default 0.0.0.0, reachable over LAN)
  --driver <name>  sim (default), xair, x32, dl32s, wing
  --preset <name>  sim desk preset: generic (default), demo, xr18, dl32s, studio
                   (hardware drivers ignore it)
  --addr <ip>      hardware mixer address (sim ignores it)
  --static-dir <d> UI directory (default: auto-detect ui/)
  --app-port <n>   enable native app TLS server on this port (app default 8845)
  --app-bind <ip>  native app bind address (default 0.0.0.0)
  --web-port <n>   enable optional HTTP Flutter browser host on this port
  --web-bind <ip>  browser bind address (default 0.0.0.0)
  --web-dir <d>    built Flutter web assets (index.html + flutter_bootstrap.js)
                  shared password: OPENFADER_SERVER_PASSWORD environment variable
  --data-dir <d>   scene library directory (R2: persisted scenes.json;
                   default: in-memory scenes only)
  --recordings <d> existing folder for new takes, for example on another disk;
                   also as OPENFADER_RECORDINGS_DIR environment variable.
                   Takes in the folders used before stay where they are
  --poll-ms <ms>   param-plane poll tick in ms (default 50 = 20 queries/s);
                   lower values speed up change detection for tests
  --poll-inflight <n> R2 poller pipelining: concurrent driver queries per
                   tick (default: sim 4, xair 1 until rig-verified)
  -h, --help       print this help
";

/// Each connection of another device takes two files, and a recording one for
/// each channel. Some systems allow a program only 256 unless it asks for more.
#[cfg(unix)]
fn allow_more_files() {
    const WANTED: libc::rlim_t = 4096;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: both calls get a valid structure that outlives them.
    let done = unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            false
        } else if limit.rlim_cur >= WANTED.min(limit.rlim_max) {
            true
        } else {
            limit.rlim_cur = WANTED.min(limit.rlim_max);
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == 0
        }
    };
    if !done {
        eprintln!(
            "openfader-serve: could not ask for more open files: {}",
            std::io::Error::last_os_error()
        );
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[cfg(unix)]
    allow_more_files();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let desktop_host = argv.iter().any(|arg| arg == "--desktop-host");
    if desktop_host && argv.len() != 1 {
        anyhow::bail!("--desktop-host accepts no other arguments");
    }
    let mut port: u16 = if desktop_host { 0 } else { 8080 };
    let mut bind = if desktop_host { "127.0.0.1" } else { "0.0.0.0" }.to_string();
    let mut poll_ms: u64 = 50;
    let mut opts = ServeOptions {
        hydrate_on_connect: desktop_host,
        preset: desktop_host.then(|| "demo".to_owned()),
        end_on_signal: true,
        ..ServeOptions::default()
    };
    // `--flag value` and `--flag=value` spell the same option.
    const VALUE_FLAGS: &[&str] = &[
        "--port",
        "--bind",
        "--driver",
        "--preset",
        "--addr",
        "--static-dir",
        "--poll-ms",
        "--poll-inflight",
        "--app-port",
        "--app-bind",
        "--web-port",
        "--web-bind",
        "--web-dir",
        "--data-dir",
    ];
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if VALUE_FLAGS.contains(&flag) => (flag, Some(value)),
            _ => (arg, None),
        };
        let mut value = || match inline {
            Some(value) => Ok(value.to_string()),
            None => {
                i += 1;
                argv.get(i)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("{flag} needs a value"))
            }
        };
        let not_number = |_| anyhow::anyhow!("{flag} must be a number");
        match flag {
            "--desktop-host" => {}
            "--sim-only" => opts.sim_only = true,
            "--port" => port = value()?.parse().map_err(not_number)?,
            "--bind" => bind = value()?,
            "--driver" => opts.driver = value()?,
            "--preset" => opts.preset = Some(value()?),
            "--addr" => opts.addr = Some(value()?),
            "--static-dir" => opts.static_dir = Some(PathBuf::from(value()?)),
            "--poll-ms" => poll_ms = value()?.parse().map_err(not_number)?,
            "--poll-inflight" => opts.poll_inflight = Some(value()?.parse().map_err(not_number)?),
            "--app-port" => opts.app_port = Some(value()?.parse()?),
            "--app-bind" => opts.app_bind = value()?.parse()?,
            "--web-port" => opts.web_port = Some(value()?.parse()?),
            "--web-bind" => opts.web_bind = value()?.parse()?,
            "--web-dir" => opts.web_dir = Some(PathBuf::from(value()?)),
            "--data-dir" => opts.data_dir = Some(PathBuf::from(value()?)),
            "--recordings" => {
                let folder = PathBuf::from(value()?);
                anyhow::ensure!(folder.is_absolute(), "--recordings needs a full path");
                std::env::set_var(openfader_serve::RECORDINGS_VARIABLE, folder);
            }
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other:?}\n{HELP}"),
        }
        i += 1;
    }

    if opts.web_port.is_some() || opts.app_port.is_some() {
        let explicit_bind = argv
            .iter()
            .any(|v| v == "--bind" || v.starts_with("--bind="));
        if !explicit_bind {
            bind = "127.0.0.1".into();
        }
        anyhow::ensure!(bind.parse::<std::net::IpAddr>()?.is_loopback(), "Remote hosting requires a loopback administration --bind; clients use --app-bind or --web-bind instead");
    }
    let sock: SocketAddr = format!("{bind}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(sock).await?;
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let _desktop_owner = if desktop_host {
        Some(desktop::start(listener.local_addr()?.port())?)
    } else {
        None
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    if desktop_host {
        anyhow::bail!("secure desktop host is not available on this platform");
    }
    if desktop_host {
        // Only after the host lock is held: a second copy must not write here.
        opts.data_dir = openfader_serve::desktop_library_dir();
        opts.keep_addresses = false;
    }
    openfader_serve::run_with_full(
        listener,
        opts,
        openfader_serve::LOCK_TTL,
        std::time::Duration::from_millis(poll_ms),
        None,
        None,
    )
    .await
}
