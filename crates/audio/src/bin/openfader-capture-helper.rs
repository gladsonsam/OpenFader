//! Single-session capture subprocess. Protocol is newline-delimited JSON on stdin/stdout.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn main() {
    use openfader_audio::monitor::MonitorConfig;
    use openfader_audio::{DeviceInfo, InsertRequest, InsertSwitch, RecorderService};
    use serde_json::{json, Value};
    use std::io::{self, BufRead, Write};
    use std::sync::mpsc;

    fn monitor_json(service: &RecorderService) -> Value {
        serde_json::to_value(service.monitor_status()).unwrap_or(Value::Null)
    }

    fn inserts_json(service: &RecorderService) -> Value {
        serde_json::to_value(service.insert_status()).unwrap_or(Value::Null)
    }

    /// A command, the count of the switch when it came in, and whether it asks
    /// for a live insert from before they were last turned off.
    type Command = (io::Result<Value>, u32, bool);

    /// The command to turn all live inserts off works here, whatever else is
    /// under way.
    fn commands(switch: InsertSwitch) -> io::Result<mpsc::Receiver<Command>> {
        let (sender, commands) = mpsc::channel();
        let read = move || {
            // The host numbers each time it turns them off.
            let mut off_count = 0;
            for line in io::stdin().lock().lines() {
                let command =
                    line.and_then(|line| serde_json::from_str::<Value>(&line).map_err(Into::into));
                let count = command.as_ref().ok().and_then(|c| c["off_count"].as_u64());
                if matches!(&command, Ok(command) if command["op"] == "inserts_off_now") {
                    switch.off();
                    off_count = off_count.max(count.unwrap_or(0));
                    continue;
                }
                let failed = command.is_err();
                let void = count.is_some_and(|asked| asked < off_count);
                if sender.send((command, switch.count(), void)).is_err() || failed {
                    break;
                }
            }
            // Nobody is left who could turn them off.
            switch.off();
        };
        std::thread::Builder::new()
            .name("commands".into())
            .spawn(read)?;
        Ok(commands)
    }

    fn send(value: Value) -> io::Result<()> {
        let mut out = io::stdout().lock();
        serde_json::to_writer(&mut out, &value)?;
        writeln!(out)?;
        out.flush()
    }
    fn with_seq(mut value: Value, seq: Option<u64>) -> Value {
        if let Some(seq) = seq {
            if let Some(object) = value.as_object_mut() {
                object.insert("request_seq".into(), json!(seq));
            }
        }
        value
    }
    /// Best-effort stage reports while preparing or committing a take.
    fn progress(generation: u64, seq: Option<u64>) -> impl Fn(&str) {
        move |stage| {
            let _ = send(with_seq(
                json!({"state":"PROGRESS","generation":generation,"stage":stage}),
                seq,
            ));
        }
    }
    fn run() -> io::Result<()> {
        let switch = InsertSwitch::default();
        let commands = commands(switch.clone())?;
        let (first, ..) = commands
            .recv()
            .map_err(|_| io::Error::other("missing prepare"))?;
        let request = first?;
        let prepare_seq = request["request_seq"].as_u64();
        let playback = request["op"] == "prepare_playback";
        if request["op"] != "prepare" && !playback {
            return Err(io::Error::other("expected prepare"));
        }
        let generation = request["generation"]
            .as_u64()
            .ok_or_else(|| io::Error::other("missing generation"))?;
        let root = request["root"]
            .as_str()
            .ok_or_else(|| io::Error::other("missing root"))?;
        let device: DeviceInfo = serde_json::from_value(request["device"].clone())?;
        let mask: Vec<bool> = if playback {
            let supplied = request
                .get("output_mask")
                .filter(|v| !v.is_null())
                .map(|value| serde_json::from_value(value.clone()))
                .transpose()?;
            openfader_audio::playback_output_mask(supplied, device.output_channels)?
        } else {
            vec![true; device.output_channels as usize]
        };
        // Lock before READY: once the parent can ask us to play, recovery can
        // prove this process has exited by acquiring the same lock.
        let _playback_guard = if playback {
            Some(openfader_audio::playback_guard(std::path::Path::new(root))?)
        } else {
            None
        };
        let session: Option<String> = serde_json::from_value(request["manual_session"].clone())?;
        let check_session = || -> io::Result<()> {
            let marker = std::path::Path::new(root).join("manual-routing-pending");
            match session.as_deref() {
                Some(id) if id.is_empty() || std::fs::read_to_string(&marker)? != id => {
                    Err(io::Error::other("manual routing session expired"))
                }
                None if playback && marker.try_exists()? => {
                    Err(io::Error::other("manual routing session required"))
                }
                _ => Ok(()),
            }
        };
        check_session()?;
        if !playback {
            send(with_seq(
                json!({"state":"PROGRESS","generation":generation,"stage":"initializing_recorder_storage"}),
                prepare_seq,
            ))?;
        }
        let input_channels = usize::from(device.input_channels);
        // The host made what it needs. A folder that is gone stays so.
        let mut service = RecorderService::open(root);
        if let Some(folder) = request["take_folder"].as_str() {
            service.set_take_folders(vec![folder.into()])?;
        }
        service.set_insert_switch(switch);
        service.select_discovered_device(device)?;
        if playback {
            service.set_playback_mask(mask)?;
            let id = request["take_id"]
                .as_str()
                .ok_or_else(|| io::Error::other("missing take_id"))?;
            let take = service.load_take(id)?;
            let listening = request["listen"] == true;
            if listening {
                service.listen()?;
                service.set_track_eq(serde_json::from_value(request["track_eq"].clone())?)?;
                service.set_track_eq_on(true);
                service.set_mix(serde_json::from_value(request["mix"].clone())?)?;
                service.set_mix_on(true);
            }
            if let Some(mapping) = request
                .get("output_mapping")
                .filter(|v| !v.is_null() && !listening)
            {
                let mapping: Vec<Option<usize>> = serde_json::from_value(mapping.clone())?;
                if mapping.len() != usize::from(take.channels) {
                    return Err(io::Error::other("mapping must include every take track"));
                }
                service.set_playback_mapping(mapping)?;
            } else if session.is_some() {
                return Err(io::Error::other("manual output mapping required"));
            }
            service.prepare_playback()?;
        } else {
            service.prepare_capture_with(progress(generation, prepare_seq))?;
        }
        send(with_seq(
            json!({"state":"READY","generation":generation}),
            prepare_seq,
        ))?;
        // The startup prepare creates the first recorder queue. A retained
        // session consumes it on commit, so later takes need a fresh queue
        // against the same open input stream.
        let mut prepared = !playback;
        for (request, switch_count, void) in commands {
            let request = request?;
            let seq = request["request_seq"].as_u64();
            if request["generation"].as_u64() != Some(generation) {
                return Err(io::Error::other("generation mismatch"));
            }
            // Seek and loop changes can also reopen the output stream.
            if playback && matches!(request["op"].as_str(), Some("play" | "seek" | "set_loop")) {
                check_session()?;
            }
            match request["op"].as_str() {
                Some("commit") if !playback => {
                    let outcome = (|| -> io::Result<()> {
                        if service.status().transport == "recording" {
                            return Err(io::Error::other("capture already recording"));
                        }
                        let id = request["take_id"]
                            .as_str()
                            .ok_or_else(|| io::Error::other("missing take_id"))?;
                        let name = match request.get("name") {
                            None | Some(Value::Null) => None,
                            Some(Value::String(name)) => Some(name.as_str()),
                            Some(_) => return Err(io::Error::other("name must be a string")),
                        };
                        let channel_names: Option<Vec<String>> = match request.get("channel_names")
                        {
                            None | Some(Value::Null) => None,
                            Some(value) => Some(
                                serde_json::from_value(value.clone()).map_err(io::Error::other)?,
                            ),
                        };
                        let sources: Vec<String> = request
                            .get("capture_sources")
                            .filter(|value| !value.is_null())
                            .map(|value| serde_json::from_value(value.clone()))
                            .transpose()?
                            .unwrap_or_default();
                        service.set_capture_sources(sources)?;
                        if !prepared {
                            service.prepare_capture_with(progress(generation, seq))?;
                            prepared = true;
                        }
                        service.commit_capture_with_channels_progress(
                            id,
                            name,
                            channel_names.as_deref(),
                            progress(generation, seq),
                        )?;
                        prepared = false;
                        Ok(())
                    })();
                    match outcome {
                        Ok(()) => send(with_seq(
                            json!({"state":"RECORDING","generation":generation,"status":service.status()}),
                            seq,
                        ))?,
                        Err(error) => {
                            // A rejected take is data, not a session failure. Clear
                            // only a half-consumed prepared queue; never the stream
                            // or an already-running take.
                            if service.status().transport != "recording" {
                                let _ = service.stop_recording();
                            }
                            prepared = false;
                            send(with_seq(
                                json!({
                                    "state":"RECORDING",
                                    "generation":generation,
                                    "error":error.to_string(),
                                    "status":service.status(),
                                    "monitor":monitor_json(&service),
                                }),
                                seq,
                            ))?;
                        }
                    }
                }
                Some("annotate") if !playback => {
                    let outcome = serde_json::from_value(request["annotation"].clone())
                        .map_err(io::Error::other)
                        .and_then(|a| service.append_recording_annotation(a));
                    match outcome {
                        Ok(receipt) => send(with_seq(
                            json!({"state":"ANNOTATED","generation":generation,"receipt":receipt,"status":service.status()}),
                            seq,
                        ))?,
                        Err(e) => send(with_seq(
                            json!({"state":"ANNOTATED","generation":generation,"error":e.to_string(),"pending":e.kind()==io::ErrorKind::WouldBlock,"status":service.status()}),
                            seq,
                        ))?,
                    }
                }
                Some("play") if playback => {
                    service.play()?;
                    send(with_seq(
                        json!({"state":"PLAYED","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("pause") if playback => {
                    service.pause()?;
                    send(with_seq(
                        json!({"state":"PAUSED","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("seek") if playback => {
                    let frame = request["frame"]
                        .as_u64()
                        .ok_or_else(|| io::Error::other("missing frame"))?;
                    service.seek(frame)?;
                    send(with_seq(
                        json!({"state":"SEEKED","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("set_loop") if playback => {
                    let start = request["start"]
                        .as_u64()
                        .ok_or_else(|| io::Error::other("missing start"))?;
                    let end = request["end"]
                        .as_u64()
                        .ok_or_else(|| io::Error::other("missing end"))?;
                    let enabled = request["enabled"]
                        .as_bool()
                        .ok_or_else(|| io::Error::other("missing enabled"))?;
                    service.set_loop(start, end, enabled)?;
                    send(with_seq(
                        json!({"state":"LOOP_SET","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("set_audible") if playback => {
                    let tracks: Vec<bool> = serde_json::from_value(request["tracks"].clone())?;
                    service.set_audible_tracks(&tracks)?;
                    send(with_seq(
                        json!({"state":"AUDIBLE_SET","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("set_track_eq_on") if playback => {
                    service.set_track_eq_on(request["on"] == true);
                    send(with_seq(
                        json!({"state":"TRACK_EQ_SET","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("set_mix_on") if playback => {
                    service.set_mix_on(request["on"] == true);
                    send(with_seq(
                        json!({"state":"MIX_SET","generation":generation,"status":service.status()}),
                        seq,
                    ))?;
                }
                Some("configure_monitor") | Some("start_monitor") | Some("stop_monitor")
                    if !playback =>
                {
                    let op = request["op"].as_str().unwrap_or("");
                    // A cable or configuration fault is reported to the host but
                    // never terminates a helper that may still be recording.
                    let result = (|| -> io::Result<()> {
                        match op {
                            "configure_monitor" | "start_monitor" => {
                                let config: MonitorConfig =
                                    serde_json::from_value(request["config"].clone())
                                        .map_err(io::Error::other)?;
                                config.validate(input_channels)?;
                                if op == "start_monitor" || service.monitor_status().active {
                                    service.start_monitor(config)?;
                                }
                                Ok(())
                            }
                            "stop_monitor" => service.stop_monitor(),
                            _ => unreachable!(),
                        }
                    })();
                    let error = result.err().map(|e| e.to_string());
                    send(with_seq(
                        json!({
                            "state":"MONITOR",
                            "generation":generation,
                            "error":error,
                            "monitor":monitor_json(&service),
                        }),
                        seq,
                    ))?;
                }
                Some("arm_insert" | "disarm_insert" | "set_insert_level" | "inserts_off")
                    if !playback =>
                {
                    // Like the monitor: a fault here never ends a recording.
                    let result = (|| -> io::Result<()> {
                        let input = || {
                            request["input"]
                                .as_u64()
                                .and_then(|input| usize::try_from(input).ok())
                                .ok_or_else(|| io::Error::other("missing input"))
                        };
                        match request["op"].as_str().unwrap_or("") {
                            "arm_insert" if void => Err(io::Error::other(
                                "Live inserts were turned off in the meantime.",
                            )),
                            "arm_insert" => {
                                let insert: InsertRequest =
                                    serde_json::from_value(request["insert"].clone())?;
                                service.arm_insert(&insert, switch_count)
                            }
                            "disarm_insert" => service.disarm_insert(input()?),
                            "set_insert_level" => {
                                let level = request["level_db"]
                                    .as_f64()
                                    .ok_or_else(|| io::Error::other("missing level_db"))?;
                                service.set_insert_level(input()?, level)
                            }
                            _ => {
                                service.all_inserts_off();
                                Ok(())
                            }
                        }
                    })();
                    send(with_seq(
                        json!({
                            "state":"INSERTS",
                            "generation":generation,
                            "error":result.err().map(|e| e.to_string()),
                            "inserts":inserts_json(&service),
                            "status":service.status(),
                            "monitor":monitor_json(&service),
                        }),
                        seq,
                    ))?;
                }
                Some("start_meter") if !playback => {
                    // Run the already prepared input so status reports live
                    // input peaks during setup. Nothing is recorded or played.
                    let error = service.start_input_meter().err().map(|e| e.to_string());
                    send(with_seq(
                        json!({
                            "state":"METER",
                            "generation":generation,
                            "error":error,
                            "status":service.status(),
                        }),
                        seq,
                    ))?;
                }
                Some("stop_recording") if !playback => {
                    // Preserve the live input and monitor output for the next
                    // take; only the legacy `stop` session is terminal.
                    let stop_error = service.stop_recording().err().map(|e| e.to_string());
                    prepared = false;
                    send(with_seq(
                        json!({
                            "state":"RECORDING_STOPPED",
                            "generation":generation,
                            "status":service.status(),
                            "monitor":monitor_json(&service),
                            "inserts":inserts_json(&service),
                            "stop_error":stop_error,
                        }),
                        seq,
                    ))?;
                }
                Some("status") => send(with_seq(
                    json!({
                        "state":"STATUS",
                        "generation":generation,
                        "status":service.status(),
                        "monitor":monitor_json(&service),
                        "inserts":inserts_json(&service),
                    }),
                    seq,
                ))?,
                Some("stop") => {
                    // Stop removes the stream and joins its writer even when an
                    // interrupted take cannot finalize. Acknowledge termination
                    // with the diagnostic intact so the host can offer recovery.
                    let stop_error = service.stop().err().map(|e| e.to_string());
                    send(with_seq(
                        json!({"state":"STOPPED","generation":generation,"status":service.status(),"stop_error":stop_error}),
                        seq,
                    ))?;
                    return Ok(());
                }
                _ => return Err(io::Error::other("unknown operation")),
            }
        }
        service.stop()
    }
    if std::env::args().nth(1).as_deref() == Some("--list-devices") {
        let result = RecorderService::new(std::env::temp_dir()).and_then(|s| s.devices());
        let response = match result {
            Ok(devices) => json!({"state":"DEVICES", "devices":devices}),
            Err(error) => json!({"state":"ERROR", "error":error.to_string()}),
        };
        if send(response).is_err() {
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--probe-output") {
        let _ = send(json!({"stage":"starting"}));
        let result = (|| -> io::Result<()> {
            let args: Vec<_> = std::env::args().collect();
            if args.len() != 4 || args[2].len() > 4096 {
                return Err(io::Error::other("expected device id and sample rate"));
            }
            let rate: u32 = args[3]
                .parse()
                .map_err(|_| io::Error::other("invalid sample rate"))?;
            send(json!({"stage":"building_stream"}))?;
            RecorderService::probe_output_with(&args[2], rate, || {
                let _ = send(json!({"stage":"stream_built"}));
            })?;
            send(json!({"stage":"stream_dropped"}))
        })();
        if let Err(error) = result {
            let message: String = error.to_string().chars().take(512).collect();
            let _ = send(json!({"stage":"error", "error":message}));
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--list-monitor-outputs") {
        // Driver and endpoint enumeration stays in this short-lived helper so
        // the serialized host worker never blocks on Windows audio APIs.
        let response = match openfader_audio::monitor::output_devices() {
            Ok(outputs) => json!({"state":"MONITOR_OUTPUTS", "outputs":outputs}),
            Err(error) => json!({"state":"ERROR", "error":error.to_string()}),
        };
        let _ = send(response);
        return;
    }
    // Closing the terminal or logging out asks every program to end at once.
    // The take is finished first: `run` ends when the host is gone.
    #[cfg(unix)]
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGPIPE] {
        // SAFETY: ignoring a signal installs no handler.
        unsafe { libc::signal(signal, libc::SIG_IGN) };
    }
    if let Err(error) = run() {
        let _ = send(json!({"state":"ERROR","error":error.to_string()}));
        std::process::exit(1);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn main() {
    eprintln!("capture helper unsupported on this platform");
    std::process::exit(1);
}
