//! Read-only live-development capture. Stored shows do not include every unsaved edit.
use openfader_transport::mackie::MackieSession;
use serde_json::json;
use std::{path::PathBuf, time::Duration};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        args.len() == 2,
        "usage: capture_state HOST:PORT NEW_OUTPUT_DIRECTORY"
    );
    let directory = PathBuf::from(&args[1]);
    std::fs::create_dir(&directory)?;
    let session = MackieSession::connect(&args[0]).await?;
    let timeout = Duration::from_secs(5);
    let name = session.get_device_name(timeout).await?;
    let firmware = session.request_firmware_info(timeout).await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let state = session.received_state();
    anyhow::ensure!(!state.values.is_empty(), "No mixer values received");
    let captured = json!({
        "endpoint": args[0], "device_name": name,
        "firmware_hex": firmware.body.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "captured_unix_seconds": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs(),
        "limitations": "Observed values and names only, not a certified restorable current-edit backup. Stored Show.zip is a separate historical archive.",
        "values": state.values, "names": state.names,
        "info_frames": state.info_frames.iter().map(|m| json!({"command":m.command as u8,"kind":m.msg_type as u8,"body":m.body})).collect::<Vec<_>>()
    });
    std::fs::write(
        directory.join("observed.json"),
        serde_json::to_vec_pretty(&captured)?,
    )?;
    println!(
        "Saved {} observed values and {} names; device {name}",
        state.values.len(),
        state.names.len()
    );
    // Save the observed state even if the separate stored-show transfer fails.
    let archive = session
        .download_show_archive_guarded(Duration::from_secs(30), &|| true)
        .await?;
    std::fs::write(directory.join("Show.zip"), &archive)?;
    println!(
        "Saved {} stored-show bytes. Current-edit restoration is not certified.",
        archive.len()
    );
    session.close();
    Ok(())
}
