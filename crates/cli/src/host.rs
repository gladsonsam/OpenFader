//! Credential discovery and authenticated communication with an existing host.
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

#[derive(Debug)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}
impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }
    /// The receipt status a failure reports to machine-readable callers.
    pub fn status(&self) -> &'static str {
        match self.code {
            4 => "uncertain",
            3 => "unavailable",
            _ => "rejected",
        }
    }
    fn uncertain() -> Self {
        Self { code: 4, message: "Command outcome uncertain; no retry was sent. Inspect state before retrying, or reuse the same request ID with this host.".into() }
    }
}
pub type Result<T> = std::result::Result<T, Failure>;

/// One request to the host: its ID, and when its key was pressed in the time
/// of the host. The host does not start a press that is too old.
#[derive(Clone, Copy)]
pub struct Press<'a> {
    pub id: &'a str,
    pub made_ms: Option<u64>,
    /// The ID of the press before this one. The host keeps their order.
    pub after: Option<&'a str>,
}
impl<'a> From<&'a str> for Press<'a> {
    fn from(id: &'a str) -> Self {
        Self {
            id,
            made_ms: None,
            after: None,
        }
    }
}

pub struct Host {
    endpoint: String,
    token: String,
    instance: String,
    pub timeout: Duration,
    /// How long a command may take until its receipt.
    receipt: Duration,
}

pub fn default_descriptor() -> Result<PathBuf> {
    #[cfg(not(target_os = "windows"))]
    let env = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .ok_or_else(|| Failure::unavailable(format!("{key} is unavailable")))
    };
    #[cfg(target_os = "windows")]
    let base = windows_local_data()?;
    #[cfg(target_os = "macos")]
    let base = env("HOME")?.join("Library/Application Support");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = match std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        Some(p) => p,
        None => env("HOME")?.join(".local/share"),
    };
    Ok(base.join("OpenFader/Recorder/host.json"))
}

#[cfg(windows)]
fn windows_local_data() -> Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
    };
    let mut raw = std::ptr::null_mut();
    // SAFETY: Windows writes a COM-allocated, NUL-terminated UTF-16 path.
    // A null token selects the current user, independently of inherited env.
    let result =
        unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw) };
    if result < 0 || raw.is_null() {
        return Err(Failure::unavailable(
            "Cannot locate the current Windows profile.",
        ));
    }
    let mut len = 0;
    // SAFETY: the successful Windows call guarantees a NUL-terminated path.
    while unsafe { *raw.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: len covers precisely the returned UTF-16 string, excluding NUL.
    let path = OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) });
    // SAFETY: raw was allocated by SHGetKnownFolderPath and is freed once.
    unsafe { CoTaskMemFree(raw.cast()) };
    Ok(PathBuf::from(path))
}

fn private_path(path: &Path, directory: bool) -> Result<std::fs::Metadata> {
    let md = std::fs::symlink_metadata(path).map_err(|_| {
        Failure::unavailable(
            "Private host descriptor not found; start OpenFader or the desktop host first.",
        )
    })?;
    if md.file_type().is_symlink() || (directory && !md.is_dir()) || (!directory && !md.is_file()) {
        return Err(Failure::unavailable(
            "Host descriptor paths must be regular, private paths (no symlinks).",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        let owner = unsafe { libc::geteuid() };
        let required = if directory { 0o700 } else { 0o600 };
        if md.uid() != owner || md.mode() & 0o077 != 0 || md.mode() & required != required {
            return Err(Failure::unavailable(
                "Host descriptor must be owned by the current user with private directory/file permissions.",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err(Failure::unavailable(
                "Host descriptor reparse points are forbidden.",
            ));
        }
        let script = r#"$ErrorActionPreference='Stop'; $a=Get-Acl -LiteralPath $env:OPENFADER_DESCRIPTOR_PATH; $u=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; if ($a.Owner -ne (New-Object System.Security.Principal.SecurityIdentifier($u)).Translate([System.Security.Principal.NTAccount]).Value -or !$a.AreAccessRulesProtected) { exit 1 }; foreach($r in $a.Access) { $sid=$r.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value; if($r.IsInherited -or ($r.AccessControlType -eq 'Allow' -and $sid -ne $u -and $sid -ne 'S-1-5-18')) { exit 1 } }"#;
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("OPENFADER_DESCRIPTOR_PATH", path)
            .output()
            .map_err(|_| Failure::unavailable("Cannot verify descriptor ACL."))?;
        if !output.status.success() {
            return Err(Failure::unavailable(
                "Host descriptor ACL must be protected and limited to its owner and SYSTEM.",
            ));
        }
    }
    Ok(md)
}

impl Host {
    pub(crate) fn instance(&self) -> &str {
        &self.instance
    }
    pub async fn discover(path: &Path, timeout: Duration) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        private_path(parent, true)?;
        private_path(path, false)?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(path)
            .map_err(|_| Failure::unavailable("Cannot open private host descriptor."))?;
        let md = file
            .metadata()
            .map_err(|_| Failure::unavailable("Cannot inspect host descriptor."))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid has no preconditions.
            if md.uid() != unsafe { libc::geteuid() }
                || md.mode() & 0o077 != 0
                || md.mode() & 0o600 != 0o600
                || !md.is_file()
            {
                return Err(Failure::unavailable(
                    "Opened descriptor is not a private current-user file.",
                ));
            }
        }
        if md.len() > 65536 {
            return Err(Failure::unavailable("Host descriptor is too large."));
        }
        use std::io::Read;
        let mut data = String::new();
        file.take(65537)
            .read_to_string(&mut data)
            .map_err(|_| Failure::unavailable("Cannot read host descriptor."))?;
        let value: Value = serde_json::from_str(&data)
            .map_err(|_| Failure::unavailable("Invalid host descriptor JSON."))?;
        let host = Self::from_descriptor(&value, timeout)?;
        let identity = host.get("/api/recorder/v1/host").await?;
        if identity["version"] != 1 || identity["instance_id"].as_str() != Some(&host.instance) {
            return Err(Failure::unavailable(
                "Host instance does not match descriptor; rediscover the running host.",
            ));
        }
        Ok(host)
    }
    fn from_descriptor(value: &Value, timeout: Duration) -> Result<Self> {
        let invalid = || Failure::unavailable("Invalid local host descriptor.");
        let endpoint = value["endpoint"].as_str().ok_or_else(invalid)?;
        // Validate the original spelling too: no aliases, credentials, paths or URL normalization.
        let port = endpoint
            .strip_prefix("http://127.0.0.1:")
            .ok_or_else(invalid)?;
        if port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok().filter(|p| *p != 0).is_none()
        {
            return Err(invalid());
        }
        let token = value["token"]
            .as_str()
            .filter(|s| s.len() >= 32 && s.bytes().all(|b| b.is_ascii_graphic()))
            .ok_or_else(invalid)?;
        let instance = value["instance_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if value["version"] != 1 {
            return Err(invalid());
        }
        Ok(Self {
            endpoint: endpoint.into(),
            token: token.into(),
            instance: instance.into(),
            timeout,
            receipt: timeout,
        })
    }
    /// Waits up to `receipt` for the receipt of a command.
    pub fn waiting(mut self, receipt: Duration) -> Self {
        self.receipt = receipt;
        self
    }
    async fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        self.request_within(self.timeout, path, body).await
    }
    async fn request_within(
        &self,
        timeout: Duration,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mutation = body.is_some();
        // A write whose reply is lost may still have happened.
        let lost = move |message: &str| {
            if mutation {
                Failure::uncertain()
            } else {
                Failure::unavailable(message)
            }
        };
        let operation = async {
            let address = self
                .endpoint
                .strip_prefix("http://")
                .expect("validated endpoint");
            let stream = TcpStream::connect(address)
                .await
                .map_err(|_| Failure::unavailable("Cannot reach local host."))?;
            let (mut sender, connection) =
                hyper::client::conn::http1::handshake(TokioIo::new(stream))
                    .await
                    .map_err(|_| Failure::unavailable("Cannot establish host connection."))?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            let bytes = body.map(|v| v.to_string()).unwrap_or_default();
            let mut request = Request::builder()
                .method(if mutation { "POST" } else { "GET" })
                .uri(path)
                .header("Host", address)
                .header("Authorization", format!("Bearer {}", self.token))
                .header("Accept", "application/json");
            if mutation {
                request = request.header("Content-Type", "application/json");
            }
            let request = request
                .body(Full::new(Bytes::from(bytes)))
                .map_err(|_| Failure::usage("Invalid request."))?;
            let response = sender
                .send_request(request)
                .await
                .map_err(|_| lost("Host connection closed."))?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED {
                return Err(Failure::usage(
                    "Host rejected authorization; rediscover its descriptor.",
                ));
            }
            if !status.is_success() {
                let mut message = format!("Host returned HTTP {}.", status.as_u16());
                let reply = Limited::new(response.into_body(), 64 * 1024).collect().await;
                if let Some(reason) = reply
                    .ok()
                    .and_then(|body| serde_json::from_slice::<Value>(&body.to_bytes()).ok())
                    .and_then(|body| body["error"].as_str().map(str::to_owned))
                {
                    message.push_str(&format!(" {reason}"));
                }
                return Err(if status.is_client_error() {
                    Failure::usage(message)
                } else if mutation {
                    let mut failure = Failure::uncertain();
                    failure.message.push_str(&format!(" {message}"));
                    failure
                } else {
                    Failure::unavailable(message)
                });
            }
            let bytes = Limited::new(response.into_body(), crate::input::MAX_JSON)
                .collect()
                .await
                .map_err(|_| lost("Invalid or oversized host response."))?
                .to_bytes();
            serde_json::from_slice(&bytes).map_err(|_| lost("Invalid host JSON response."))
        };
        tokio::time::timeout(timeout, operation)
            .await
            .unwrap_or_else(|_| Err(lost("Host request timed out.")))
    }
    pub async fn api(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        validate_api(method, path)?;
        match method {
            "GET" if body.is_none() => self.get(path).await,
            "POST" => {
                self.request(path, Some(body.unwrap_or_else(|| json!({}))))
                    .await
            }
            _ => Err(Failure::usage("GET requests cannot have a JSON body.")),
        }
    }
    /// POST-based read/query endpoints (inspection and waveform generation).
    pub async fn query(&self, path: &str, body: Value) -> Result<Value> {
        self.request(path, Some(body)).await.map_err(|failure| {
            if failure.code == 4 {
                Failure::unavailable("Recorder query timed out or returned an incomplete response.")
            } else {
                failure
            }
        })
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(path, None).await
    }
    pub async fn command(
        &self,
        action: &str,
        args: Value,
        press: impl Into<Press<'_>>,
    ) -> Result<Value> {
        let Press {
            id: request_id,
            made_ms,
            after,
        } = press.into();
        // A recall answers when its levels have arrived.
        let fade = args["fade_ms"].as_u64().unwrap_or(0).min(60_000);
        let timeout = self.receipt + Duration::from_millis(fade);
        let mut command = json!({"request_id":request_id,"action":action,"args":args});
        if let Some(made) = made_ms {
            command["made_ms"] = json!(made);
        }
        if let Some(after) = after {
            command["after"] = json!(after);
        }
        let value = self
            .request_within(timeout, "/api/automation/v1/command", Some(command))
            .await
            .map_err(|mut failure| {
                if failure.code == 4 {
                    failure
                        .message
                        .push_str(&format!(" Request ID: {request_id}"));
                }
                failure
            })?;
        if value["version"] != 1
            || value["request_id"].as_str() != Some(request_id)
            || !value["ok"].is_boolean()
            || !value["status"].is_string()
        {
            let mut failure = Failure::uncertain();
            failure
                .message
                .push_str(&format!(" Request ID: {request_id}"));
            return Err(failure);
        }
        Ok(value)
    }
    pub(crate) async fn socket(
        &self,
    ) -> Result<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>>
    {
        let mut request = format!("{}/ws", self.endpoint.replacen("http:", "ws:", 1))
            .into_client_request()
            .map_err(|_| Failure::unavailable("Invalid console URL."))?;
        request.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", self.token)
                .parse()
                .map_err(|_| Failure::unavailable("Invalid credential."))?,
        );
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(crate::input::MAX_JSON))
            .max_frame_size(Some(crate::input::MAX_JSON));
        let (socket, _) = tokio::time::timeout(
            self.timeout,
            tokio_tungstenite::connect_async_with_config(request, Some(config), true),
        )
        .await
        .map_err(|_| Failure::unavailable("Console connection timed out."))?
        .map_err(|_| Failure::unavailable("Console connection rejected."))?;
        Ok(socket)
    }
    /// A persistent client session for focus, subscriptions, locks and gestures.
    /// Invalid local commands and engine errors are events, not disconnects.
    pub async fn console(&self) -> Result<()> {
        let (mut sender, mut receiver) = self.socket().await?.split();
        // Set before closing: the host's reply can arrive before the task ends.
        let closing = Arc::new(AtomicBool::new(false));
        let input_closing = closing.clone();
        let mut input = tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(tokio::io::stdin());
            loop {
                let Some(line) = crate::mcp::read_message(&mut reader).await.map_err(|_| {
                    Failure::usage("Invalid or oversized console line (limit 160 MiB).")
                })?
                else {
                    input_closing.store(true, Ordering::Release);
                    sender
                        .close()
                        .await
                        .map_err(|_| Failure::unavailable("Console close failed."))?;
                    return Ok::<(), Failure>(());
                };
                let command = serde_json::from_slice::<Value>(&line)
                    .map_err(|_| Failure::usage("Invalid command JSON."))
                    .and_then(|command| crate::input::engine(&command).map(|_| command));
                match command {
                    Ok(command) => sender
                        .send(Message::Text(command.to_string().into()))
                        .await
                        .map_err(|_| Failure::uncertain())?,
                    Err(error) => println!(
                        "{}",
                        json!({"type":"error","source":"cli","error":error.message})
                    ),
                }
            }
        });
        let mut eof = false;
        loop {
            tokio::select! {
                result = &mut input, if !eof => {
                    match result { Ok(Ok(())) => eof = true, Ok(Err(error)) => return Err(error), Err(_) => return Err(Failure::unavailable("Console input task failed.")) }
                }
                frame = receiver.next() => {
                    match frame {
                        Some(Ok(Message::Text(text))) => {
                            let _: Value = serde_json::from_str(&text).map_err(|_|Failure::unavailable("Invalid console event."))?;
                            println!("{text}");
                        }
                        Some(Ok(Message::Binary(bytes))) => println!("{}",json!({"type":"binary_frame","encoding":"hex","data":bytes.iter().map(|b|format!("{b:02x}")).collect::<String>()})),
                        Some(Ok(Message::Close(_))) | None => {
                            input.abort();
                            return if closing.load(Ordering::Acquire) { Ok(()) } else { Err(Failure::unavailable("Console closed by host; session state is no longer held.")) };
                        }
                        Some(Err(_)) => { input.abort(); return Err(Failure::unavailable("Console disconnected; session state is no longer held.")); }
                        _ => {}
                    }
                }
            }
        }
    }
    pub async fn watch(&self, meters: bool) -> Result<()> {
        let mut socket = self.socket().await?;
        socket
            .send(Message::Text(
                json!({"cmd":"hello","binary_meters":false})
                    .to_string()
                    .into(),
            ))
            .await
            .map_err(|_| Failure::unavailable("Watch handshake failed."))?;
        while let Some(frame) = socket.next().await {
            match frame.map_err(|_| Failure::unavailable("Watch disconnected."))? {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|_| Failure::unavailable("Invalid watch event."))?;
                    if meters
                        || !matches!(
                            value["type"].as_str(),
                            Some(
                                "meters"
                                    | "meter"
                                    | "meter_frame"
                                    | "output_meters"
                                    | "dynamics_meters"
                                    | "gr"
                                    | "automix_gain"
                                    | "taps"
                                    | "spectrum"
                                    | "audio_spectrum"
                            )
                        )
                    {
                        println!("{text}");
                    }
                }
                Message::Close(_) => return Err(Failure::unavailable("Watch closed by host.")),
                _ => {}
            }
        }
        Err(Failure::unavailable("Watch disconnected."))
    }
}

pub fn validate_api(method: &str, path: &str) -> Result<()> {
    let uri = path
        .parse::<hyper::Uri>()
        .map_err(|_| Failure::usage("Invalid local API path."))?;
    if !matches!(method, "GET" | "POST")
        || !path.starts_with("/api/")
        || uri.scheme().is_some()
        || uri.authority().is_some()
        || path.contains(['#', '\\'])
        || path.contains("//")
        || path.split('/').any(|part| matches!(part, "." | ".."))
        || !path.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Failure::usage(
            "Use GET or POST and a local relative /api/ path, without traversal, fragments or credentials.",
        ));
    }
    Ok(())
}

pub fn request_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::unavailable("Cannot generate request ID."))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn get_does_not_advertise_an_absent_json_body() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = Host {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            token: "x".repeat(32),
            instance: "i".into(),
            timeout: Duration::from_secs(2),
            receipt: Duration::from_secs(2),
        };
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_http(&mut stream).await;
            assert!(request.starts_with("GET /api/remote/v1/status HTTP/1.1"));
            assert!(
                !request.to_lowercase().contains("content-type:"),
                "Optional<Json> server handlers must receive no body on GET"
            );
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await
                .unwrap();
        });
        assert_eq!(host.get("/api/remote/v1/status").await.unwrap(), json!({}));
        server.await.unwrap();
    }
    #[test]
    fn only_literal_loopback_endpoints_are_accepted() {
        for endpoint in [
            "http://localhost:1234",
            "https://127.0.0.1:1234",
            "http://127.0.0.1:1234/",
            "http://127.0.0.1:1234?token=x",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://user@127.0.0.1:1234",
        ] {
            assert!(Host::from_descriptor(
                &json!({"version":1,"endpoint":endpoint,"token":"x".repeat(32),"instance_id":"i"}),
                Duration::from_secs(1)
            )
            .is_err());
        }
        assert!(Host::from_descriptor(&json!({"version":1,"endpoint":"http://127.0.0.1:1234","token":"x".repeat(32),"instance_id":"i"}), Duration::from_secs(1)).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_public_and_symlink_descriptors() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("openfader-cli-{}", request_id().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("host.json");
        std::fs::write(&file, "{}").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(private_path(&file, false).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(private_path(&file, false).is_ok());
        let link = dir.join("link");
        symlink(&file, &link).unwrap();
        assert!(private_path(&link, false).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    async fn read_http(stream: &mut TcpStream) -> String {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        loop {
            let mut chunk = [0u8; 4096];
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..pos]).to_lowercase();
                let len = headers
                    .lines()
                    .find_map(|s| {
                        s.strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if bytes.len() >= pos + 4 + len {
                    break;
                }
            }
        }
        String::from_utf8(bytes).unwrap()
    }
    #[tokio::test]
    async fn authenticated_command_preserves_domain_rejection_and_id() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = Host {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            token: "x".repeat(32),
            instance: "i".into(),
            timeout: Duration::from_secs(2),
            receipt: Duration::from_secs(2),
        };
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_http(&mut stream).await;
            assert!(request.starts_with("POST /api/automation/v1/command HTTP/1.1"));
            assert!(
                request
                    .to_lowercase()
                    .contains(&format!("authorization: bearer {}", "x".repeat(32)))
            );
            let body: Value =
                serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body["request_id"], "test-id");
            let body = json!({"version":1,"request_id":"test-id","status":"rejected","ok":false,"error":"unsupported target"}).to_string();
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let response = host
            .command("mute", json!({"target":"rtn/01","muted":true}), "test-id")
            .await
            .unwrap();
        assert_eq!(response["ok"], false);
        server.await.unwrap();
    }
    #[tokio::test]
    async fn sent_command_timeout_is_uncertain_without_retry() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = Host {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            token: "x".repeat(32),
            instance: "i".into(),
            timeout: Duration::from_millis(30),
            receipt: Duration::from_millis(30),
        };
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            read_http(&mut stream).await;
            assert!(
                tokio::time::timeout(Duration::from_millis(100), listener.accept())
                    .await
                    .is_err()
            );
        });
        let failure = host
            .command("disconnect", json!({}), "recover-this-id")
            .await
            .unwrap_err();
        assert_eq!(failure.code, 4);
        assert!(failure.message.contains("recover-this-id"));
        assert!(!failure.message.contains(&"x".repeat(32)));
        server.await.unwrap();
    }
}
