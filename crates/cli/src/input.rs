//! Bounded JSON input shared by advanced commands and recorder operations.
use crate::host::{Failure, Result};
use serde_json::Value;
use std::io::Read;
pub const MAX_JSON: usize = 160 * 1024 * 1024;
pub fn json(raw: &str) -> Result<Value> {
    let bytes = if raw == "-" {
        read(std::io::stdin().lock())?
    } else if let Some(path) = raw.strip_prefix('@') {
        let file = std::fs::File::open(path)
            .map_err(|_| Failure::usage("Cannot open JSON input file."))?;
        read(file)?
    } else {
        if raw.len() > MAX_JSON {
            return Err(Failure::usage("JSON input exceeds 160 MiB."));
        }
        raw.as_bytes().to_vec()
    };
    serde_json::from_slice(&bytes).map_err(|_| Failure::usage("Invalid JSON input."))
}
fn read(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_JSON + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::usage("Cannot read JSON input."))?;
    if bytes.len() > MAX_JSON {
        return Err(Failure::usage("JSON input exceeds 160 MiB."));
    }
    Ok(bytes)
}
pub fn engine(command: &Value) -> Result<()> {
    if !command.is_object() {
        return Err(Failure::usage("Engine command must be an object."));
    }
    if command["cmd"] == "connect"
        && !command["driver"]
            .as_str()
            .is_some_and(|driver| !driver.is_empty())
    {
        return Err(Failure::usage(
            "Engine connect requires an explicit driver.",
        ));
    }
    openfader_engine::protocol::parse_cmd(&command.to_string())
        .map(|_| ())
        .map_err(Failure::usage)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn engine_input_uses_full_typed_protocol() {
        assert!(engine(&serde_json::json!({"cmd":"focus","chs":[0,1]})).is_ok());
        assert!(engine(&serde_json::json!({"cmd":"fader","ch":0,"value":0.5})).is_ok());
        assert!(engine(&serde_json::json!({"cmd":"fader","value":0.5})).is_err());
        assert!(engine(&serde_json::json!({"cmd":"arbitrary_shell","command":"true"})).is_err());
        assert!(read(vec![0u8; MAX_JSON + 1].as_slice()).is_err());
    }
}
