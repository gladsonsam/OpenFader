//! Optional same-origin Flutter web host. Native clients retain their TLS listener.
use super::*;
use axum::{
    extract::Request,
    middleware::{self, Next},
};

const COOKIE: &str = "openfader_web_session";

pub(super) fn resolve_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir);
    }
    if let Some(dir) = std::env::var_os("OPENFADER_WEB_DIR") {
        return Some(dir.into());
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("../Resources/web"));
            candidates.push(parent.join("web"));
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/build/web"));
    candidates.into_iter().find(|dir| assets_available(dir))
}
fn assets_available(dir: &StdPath) -> bool {
    dir.join("index.html").is_file() && dir.join("flutter_bootstrap.js").is_file()
}
pub(super) fn token(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|entry| {
            let (key, value) = entry.trim().split_once('=')?;
            (key == COOKIE && !value.is_empty()).then_some(value)
        })
}
pub(super) fn authorized_token<'a>(
    app: &AppState,
    headers: &'a axum::http::HeaderMap,
) -> Option<&'a str> {
    authorized_client(app, headers).map(|(token, _)| token)
}

fn authorized_client<'a>(
    app: &AppState,
    headers: &'a axum::http::HeaderMap,
) -> Option<(&'a str, String)> {
    let token = token(headers)?;
    let id = app.remote.access.authenticate(token)?;
    app.remote
        .web_clients
        .lock()
        .unwrap()
        .contains(&id)
        .then_some((token, id))
}
fn same_origin(headers: &axum::http::HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.parse::<axum::http::Uri>().ok())
    else {
        return false;
    };
    origin.scheme_str() == Some("http")
        && origin
            .authority()
            .is_some_and(|a| a.as_str().eq_ignore_ascii_case(host))
        && origin.path_and_query().is_none_or(|p| p.as_str() == "/")
}
/// Whether the page was opened with an address or a name of the local network.
/// The owner of any other name can let it point to this computer, and a page of
/// theirs then counts as one of this host.
fn local_name(headers: &axum::http::HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let Some(host) = host.and_then(|h| h.parse::<axum::http::uri::Authority>().ok()) else {
        return false;
    };
    let name = host.host().trim_end_matches('.').to_ascii_lowercase();
    let address = name.trim_start_matches('[').trim_end_matches(']');
    address.parse::<std::net::IpAddr>().is_ok()
        || !name.contains('.')
        || [".local", ".lan", ".home", ".internal", ".home.arpa", ".localdomain"]
            .iter()
            .any(|end| name.ends_with(end))
}
async fn origin_guard(
    AxumState(app): AxumState<AppState>,
    request: Request,
    next: Next,
) -> axum::response::Response {
    let needs_origin = !matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) || request.uri().path() == "/ws";
    if needs_origin && !same_origin(request.headers()) {
        return error_reply(
            StatusCode::FORBIDDEN,
            "same-origin browser request required",
        )
        .into_response();
    }
    // Tabs share the HttpOnly cookie. A second sign-in may replace it
    // after the first tab opened. Match the public sign-in ID *after*
    // cookie authorization, including the WebSocket upgrade and logout.
    // Older clients omit the ID and keep the existing cookie contract.
    let path = request.uri().path();
    let expected = if path == "/ws" {
        let Ok(Query(mut params)) =
            Query::<std::collections::HashMap<String, String>>::try_from_uri(request.uri())
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        params.remove("client_id")
    } else if path.starts_with("/api/") || path == "/web/disconnect" {
        request
            .headers()
            .get("x-openfader-client")
            .map(|id| id.to_str().unwrap_or_default().to_owned())
    } else {
        None
    };
    let needs_client = path.starts_with("/api/") || expected.is_some();
    if needs_client && !app.remote.access.is_enabled() {
        // The host closes. That ends no sign-in, so the page may try again.
        return error_reply(StatusCode::SERVICE_UNAVAILABLE, "remote access disabled")
            .into_response();
    }
    if needs_client
        && !authorized_client(&app, request.headers())
            .is_some_and(|(_, id)| expected.as_ref().is_none_or(|expected| *expected == id))
    {
        let mut response =
            error_reply(StatusCode::UNAUTHORIZED, "Browser login required").into_response();
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
        return response;
    }
    let sensitive =
        request.uri().path().starts_with("/api/") || request.uri().path().starts_with("/web/");
    let mut response = next.run(request).await;
    if sensitive {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
    response
}
/// A browser that is kept goes on as the same client after a reload.
async fn connect_info(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> Json<serde_json::Value> {
    let joined = authorized_client(&app, &headers)
        .map(|(_, id)| id)
        .filter(|id| app.remote.access.browsers().contains(id));
    Json(
        serde_json::json!({"password_required":app.remote.access.password_required(),"client_id":joined}),
    )
}
/// Notes the client as one of the browser and gives it its cookie. It is of use
/// for as long as the owner keeps the client.
fn signed_in(app: &AppState, client: remote_access::ClientCredential) -> axum::response::Response {
    const KEPT: u32 = 400 * 24 * 60 * 60;
    app.remote
        .web_clients
        .lock()
        .unwrap()
        .insert(client.client_id.clone());
    (
        [(
            header::SET_COOKIE,
            format!(
                "{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={KEPT}",
                client.bearer_token
            ),
        )],
        Json(serde_json::json!({"client_id":client.client_id})),
    )
        .into_response()
}
/// Uses the one-time secret of a code. The browser stays a joined device until
/// the owner removes it, or for as long as it keeps a cookie.
async fn join(
    AxumState(app): AxumState<AppState>,
    Json(body): Json<serde_json::Value>,
) -> axum::response::Response {
    let secret = body["secret"].as_str().unwrap_or("");
    let name = body["device"].as_str().unwrap_or("");
    match app.remote.access.exchange_in_browser(secret, name) {
        Ok(client) => signed_in(&app, client),
        Err(_) => error_reply(StatusCode::UNAUTHORIZED, "Code has ended").into_response(),
    }
}
async fn connect(
    AxumState(app): AxumState<AppState>,
    peer: Option<Peer>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> axum::response::Response {
    // Another website does not know a password. Without one nothing else would
    // keep it out.
    if !app.remote.access.password_required() && !local_name(&headers) {
        return error_reply(
            StatusCode::FORBIDDEN,
            "Open this page with the IP address of the computer, or set a password",
        )
        .into_response();
    }
    let kept = token(&headers).unwrap_or_default().to_owned();
    let kept = Some((remote_access::Keeper::Browser, kept));
    match sign_in(app.remote.clone(), peer, body, kept).await {
        Ok(Ok(client)) => signed_in(&app, client),
        Ok(Err(e)) if e.to_string() == "retry later" => error_reply(
            StatusCode::TOO_MANY_REQUESTS,
            "Please wait before trying again",
        )
        .into_response(),
        _ => error_reply(
            StatusCode::UNAUTHORIZED,
            "Invalid server password or server disabled",
        )
        .into_response(),
    }
}
async fn disconnect(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    if let Some(token) = authorized_token(&app, &headers) {
        if let Some(id) = app.remote.access.authenticate(token) {
            app.remote.web_clients.lock().unwrap().remove(&id);
            app.remote.access.revoke(&id);
        }
    }
    (
        [(
            header::SET_COOKIE,
            format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"),
        )],
        Json(serde_json::json!({"ok":true})),
    )
}
async fn root(AxumState(app): AxumState<AppState>) -> axum::response::Response {
    asset(&app, "index.html").await
}
async fn file(
    AxumState(app): AxumState<AppState>,
    Path(path): Path<String>,
) -> axum::response::Response {
    asset(&app, &path).await
}
async fn asset(app: &AppState, path: &str) -> axum::response::Response {
    let Some(dir) = app.static_dir.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if path.split('/').any(|part| part == ".." || part == ".") || path.contains('\\') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(root) = tokio::fs::canonicalize(dir).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let requested = root.join(path);
    let path = match tokio::fs::canonicalize(&requested).await {
        Ok(path) if path.starts_with(&root) && path.is_file() => path,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) if StdPath::new(path).extension().is_none() && !path.starts_with("api/") => {
            root.join("index.html")
        }
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    content_type(path.to_str().unwrap_or("")),
                ),
                (header::CACHE_CONTROL, "no-cache"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
fn router(app: AppState) -> Router {
    Router::new()
        .route("/web/connect", get(connect_info).post(connect))
        .route("/web/join", axum::routing::post(join))
        .route("/web/disconnect", axum::routing::post(disconnect))
        .merge(client_routes())
        .route("/", get(root))
        .route("/{*path}", get(file))
        .layer(middleware::from_fn_with_state(app.clone(), origin_guard))
        .with_state(app)
}
pub(super) fn save_preference(
    app: &AppState,
    address: Option<std::net::SocketAddr>,
) -> Result<(), String> {
    match &app.remote.web_preferences {
        Some(path) => save_address(path, address),
        None => Ok(()),
    }
}
/// The listener for the app on other devices has its choice beside that for
/// browsers.
fn app_preferences(app: &AppState) -> Option<PathBuf> {
    let path = app.remote.web_preferences.as_ref()?;
    Some(path.with_file_name("app-host.json"))
}
pub(super) fn save_app_preference(
    app: &AppState,
    address: Option<std::net::SocketAddr>,
) -> Result<(), String> {
    match app_preferences(app) {
        Some(path) => save_address(&path, address),
        None => Ok(()),
    }
}
pub(super) async fn restore_app(
    app: &AppState,
    listener: &mut Option<RemoteListener>,
) -> Result<(), String> {
    let Some(address) = app_preferences(app)
        .map(|path| saved_address(&path))
        .transpose()?
        .flatten()
    else {
        return Ok(());
    };
    enable_app_listener(app, listener, address.ip(), address.port()).await
}

/// A port that is taken at the start can become free, such as when the host
/// before this one still closes. Try again until both listeners run or are
/// not wanted any more.
pub(super) async fn keep_restoring(app: AppState) {
    const PAUSE: std::time::Duration = std::time::Duration::from_secs(3);
    loop {
        tokio::time::sleep(PAUSE).await;
        // Held to the end, so that switching one off cannot fall in between.
        let mut listener = app.remote.listener.lock().await;
        let native = restore_app(&app, &mut listener).await;
        *app.remote.app_startup_error.lock().unwrap() = native.as_ref().err().cloned();
        let web = restore(&app).await;
        *app.remote.web_startup_error.lock().unwrap() = web.as_ref().err().cloned();
        if native.is_ok() && web.is_ok() {
            return;
        }
    }
}
fn save_address(path: &StdPath, address: Option<std::net::SocketAddr>) -> Result<(), String> {
    let save = || -> anyhow::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid settings directory"))?;
        std::fs::create_dir_all(parent)?;
        let temporary = path.with_extension("tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        use std::io::Write;
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec(
            &address.map(|address| address.to_string()),
        )?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    };
    save().map_err(|e| format!("Could not save server setting: {e}"))
}

pub(super) async fn set_enabled(
    app: &AppState,
    ip: std::net::IpAddr,
    port: u16,
    native_enabled: bool,
) -> Result<(), String> {
    let already_enabled = app.remote.web_listener.lock().await.is_some();
    enable(app, ip, port).await?;
    let address = app
        .remote
        .web_listener
        .lock()
        .await
        .as_ref()
        .map(|(a, _, _)| *a);
    if let Err(error) = save_preference(app, address) {
        if !already_enabled {
            disable(app, native_enabled).await;
        }
        return Err(error);
    }
    *app.remote.web_startup_error.lock().unwrap() = None;
    Ok(())
}

fn saved_address(path: &StdPath) -> Result<Option<std::net::SocketAddr>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read server setting: {error}")),
    };
    let saved: Option<String> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Could not read server setting: {e}"))?;
    saved
        .map(|address| {
            address
                .parse()
                .map_err(|e| format!("Could not read server address: {e}"))
        })
        .transpose()
}

pub(super) async fn restore(app: &AppState) -> Result<(), String> {
    let Some(path) = &app.remote.web_preferences else {
        return Ok(());
    };
    match saved_address(path)? {
        Some(address) => enable(app, address.ip(), address.port()).await,
        None => Ok(()),
    }
}

pub(super) async fn status(app: &AppState) -> serde_json::Value {
    let listener = app.remote.web_listener.lock().await;
    let available = app
        .remote
        .web_dir
        .as_ref()
        .is_some_and(|dir| assets_available(dir));
    let urls: Vec<String> = listener
        .as_ref()
        .map(|(addr, _, _)| {
            if addr.ip().is_unspecified() {
                openfader_transport::discovery::shared_addresses()
                    .into_iter()
                    .map(|ip| format!("http://{ip}:{}/", addr.port()))
                    .collect()
            } else {
                vec![format!("http://{addr}/")]
            }
        })
        .unwrap_or_default();
    serde_json::json!({"web_enabled":listener.is_some(),"web_port":listener.as_ref().map(|(a,_,_)|a.port()),"web_bind":listener.as_ref().map(|(a,_,_)|a.ip().to_string()),"web_urls":urls,"web_assets_available":available,"web_reason":if !available {Some("Browser app is missing from this installation".to_owned())} else {app.remote.web_startup_error.lock().unwrap().clone()}})
}
pub(super) fn bind_error(port: u16, what: &str, error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AddrInUse => {
            format!("Port {port} is already in use. Stop the other server and try again.")
        }
        std::io::ErrorKind::PermissionDenied => {
            format!("Permission denied for {what} on port {port}.")
        }
        _ => format!("Could not start {what} on port {port}: {error}"),
    }
}
pub(super) async fn enable(app: &AppState, ip: std::net::IpAddr, port: u16) -> Result<(), String> {
    let Some(dir) = app
        .remote
        .web_dir
        .as_ref()
        .filter(|dir| assets_available(dir))
    else {
        return Err(
            "Flutter web assets are unavailable. Build and bundle the web app first.".into(),
        );
    };
    let mut listener = app.remote.web_listener.lock().await;
    if let Some((addr, _, _)) = &*listener {
        return if addr.port() == port && addr.ip() == ip {
            Ok(())
        } else {
            Err("Disable browser hosting before changing its address or port".into())
        };
    }
    let bound = tokio::net::TcpListener::bind((ip, port))
        .await
        .map_err(|e| bind_error(port, "web access", e))?;
    let addr = bound.local_addr().map_err(|e| e.to_string())?;
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let mut state = app.clone();
    state.remote_audience = true;
    state.web_audience = true;
    state.static_dir = Some(Arc::new(dir.clone()));
    let router = router(state);
    app.remote.access.set_enabled(true);
    let task = tokio::spawn(async move {
        // Advertise only after assets and the explicitly enabled listener exist.
        // This cookie/same-origin endpoint is labelled browser-only, never native.
        let _advertisement =
            match openfader_transport::server_discovery::ServerAdvertisement::start_browser(addr) {
                Ok(advertisement) => advertisement,
                Err(error) => {
                    eprintln!(
                        "openfader-serve: browser discovery advertisement unavailable: {error}"
                    );
                    None
                }
            };
        remote_listener::serve_plain(bound, router, async {
            let _ = stopped.await;
        })
        .await;
    });
    *listener = Some((addr, stop, task));
    Ok(())
}
pub(super) async fn disable(app: &AppState, native_enabled: bool) {
    {
        let mut clients = app.remote.web_clients.lock().unwrap();
        for id in clients.iter() {
            app.remote.access.end_session(id);
        }
        // Those that joined can come back when the browser is allowed again.
        *clients = app.remote.access.browsers();
    }
    stop_listener(app.remote.web_listener.lock().await.take()).await;
    if !native_enabled {
        app.remote.access.set_enabled(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    fn fixture(label: &str) -> (AppState, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "openfader-web-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("index.html"), "flutter fixture index").unwrap();
        std::fs::write(root.join("flutter_bootstrap.js"), "fixtureBootstrap();").unwrap();
        let remote = Arc::new(RemoteHost {
            access: remote_access::RemoteAccess::new(&MemoryIdentity::default())
                .unwrap()
                .with_password_file(root.join("password.json"))
                .unwrap(),
            listener: Mutex::new(None),
            web_listener: Mutex::new(None),
            web_clients: std::sync::Mutex::new(HashSet::new()),
            web_dir: Some(root.clone()),
            web_preferences: Some(root.join("web-host.json")),
            web_startup_error: std::sync::Mutex::new(None),
            app_startup_error: std::sync::Mutex::new(None),
            microphone_authorized: std::sync::atomic::AtomicBool::new(false),
        });
        (
            AppState {
                automation: None,
                plugins: None,
                engine: openfader_engine::Engine::new(Default::default()),
                static_dir: None,
                sim_only: true,
                recorder: None,
                recorder_token: None,
                desktop_instance: None,
                shutdown: Arc::new(Notify::new()),
                remote,
                remote_audience: false,
                web_audience: false,
            },
            root,
        )
    }
    async fn request(
        addr: std::net::SocketAddr,
        method: &str,
        path: &str,
        extra: &str,
        body: &str,
    ) -> String {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let data=format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{extra}Content-Length: {}\r\n\r\n{body}",body.len());
        stream.write_all(data.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        String::from_utf8(bytes).unwrap()
    }
    fn cookie(response: &str) -> String {
        response
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn hosting_choice_survives_restart_and_stop() {
        let (app, root) = fixture("restore");
        let ip = "127.0.0.1".parse().unwrap();
        set_enabled(&app, ip, 0, false).await.unwrap();
        let address = app.remote.web_listener.lock().await.as_ref().unwrap().0;
        disable(&app, false).await;
        restore(&app).await.unwrap();
        assert_eq!(
            app.remote.web_listener.lock().await.as_ref().unwrap().0,
            address
        );
        assert!(request(address, "GET", "/", "", "")
            .await
            .contains("flutter fixture index"));
        save_preference(&app, None).unwrap();
        disable(&app, false).await;
        restore(&app).await.unwrap();
        assert!(!status(&app).await["web_enabled"].as_bool().unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn saved_hosting_failure_keeps_admin_host_available() {
        let (app, root) = fixture("restore-failure");
        let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        save_preference(&app, Some(occupied.local_addr().unwrap())).unwrap();
        assert!(restore(&app).await.unwrap_err().contains("already in use"));
        assert_eq!(status(&app).await["web_enabled"], false);
        drop(occupied);
        restore(&app).await.unwrap();
        disable(&app, false).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn browser_cookie_origin_and_static_boundaries() {
        let (app, root) = fixture("cookie");
        enable(&app, "127.0.0.1".parse().unwrap(), 0).await.unwrap();
        let addr = app.remote.web_listener.lock().await.as_ref().unwrap().0;
        assert!(request(addr, "GET", "/api/recorder/v1/state", "", "")
            .await
            .starts_with("HTTP/1.1 401"));
        let index = request(addr, "GET", "/", "", "").await;
        assert!(index.starts_with("HTTP/1.1 200"));
        assert!(index.contains("flutter fixture index"));
        let missing = request(addr, "GET", "/missing.js", "", "").await;
        assert!(missing.starts_with("HTTP/1.1 404"));
        let bad = request(
            addr,
            "POST",
            "/web/connect",
            "Origin: http://other.invalid\r\nContent-Type: application/json\r\n",
            "{}",
        )
        .await;
        assert!(bad.starts_with("HTTP/1.1 403"));
        let origin = format!("Origin: http://{addr}\r\nContent-Type: application/json\r\n");
        let login = request(addr, "POST", "/web/connect", &origin, "{}").await;
        assert!(login.starts_with("HTTP/1.1 200"));
        assert!(login.contains("HttpOnly; SameSite=Strict"));
        let cookie = cookie(&login);
        let body = login.split("\r\n\r\n").nth(1).unwrap();
        assert!(!body.contains("token"));
        let mut ws = format!("ws://{addr}/ws").into_client_request().unwrap();
        ws.headers_mut()
            .insert(header::ORIGIN, format!("http://{addr}").parse().unwrap());
        ws.headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        let (socket, _) = tokio_tungstenite::connect_async(ws).await.unwrap();
        drop(socket);
        let mut bad_ws = format!("ws://{addr}/ws").into_client_request().unwrap();
        bad_ws
            .headers_mut()
            .insert(header::ORIGIN, "http://other.invalid".parse().unwrap());
        bad_ws
            .headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        assert!(tokio_tungstenite::connect_async(bad_ws).await.is_err());
        let logout = request(
            addr,
            "POST",
            "/web/disconnect",
            &format!("{origin}Cookie: {cookie}\r\n"),
            "{}",
        )
        .await;
        assert!(logout.starts_with("HTTP/1.1 200"));
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        assert!(authorized_token(&app, &headers).is_none());
        #[cfg(unix)]
        {
            let outside = root.with_extension("secret");
            std::fs::write(&outside, "private outside").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("outside.txt")).unwrap();
            assert!(request(addr, "GET", "/outside.txt", "", "")
                .await
                .starts_with("HTTP/1.1 404"));
            std::fs::remove_file(outside).unwrap();
        }
        disable(&app, false).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn missing_flutter_assets_do_not_claim_hosting_success() {
        let (app, root) = fixture("missing");
        std::fs::remove_file(root.join("flutter_bootstrap.js")).unwrap();
        assert!(enable(&app, "127.0.0.1".parse().unwrap(), 0).await.is_err());
        let status = status(&app).await;
        assert_eq!(status["web_enabled"], false);
        assert_eq!(status["web_assets_available"], false);
        assert!(status["web_reason"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn shared_password_and_independent_native_sessions() {
        let (app, root) = fixture("password");
        app.remote
            .access
            .set_password("web-fixture-password")
            .unwrap();
        enable(&app, "127.0.0.1".parse().unwrap(), 0).await.unwrap();
        let addr = app.remote.web_listener.lock().await.as_ref().unwrap().0;
        assert!(request(addr, "GET", "/web/connect", "", "")
            .await
            .contains("\"password_required\":true"));
        let origin = format!("Origin: http://{addr}\r\nContent-Type: application/json\r\n");
        assert!(request(addr, "POST", "/web/connect", &origin, "{}")
            .await
            .starts_with("HTTP/1.1 401"));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(request(
            addr,
            "POST",
            "/web/connect",
            &origin,
            r#"{"password":"wrong"}"#
        )
        .await
        .starts_with("HTTP/1.1 401"));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let login = request(
            addr,
            "POST",
            "/web/connect",
            &origin,
            r#"{"password":"web-fixture-password"}"#,
        )
        .await;
        assert!(login.starts_with("HTTP/1.1 200"));
        let cookie = cookie(&login);
        let native = app.remote.access.connect("web-fixture-password").unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        assert!(authorized_token(&app, &headers).is_some());
        disable(&app, true).await;
        assert!(authorized_token(&app, &headers).is_none());
        assert!(app
            .remote
            .access
            .authenticate(&native.bearer_token)
            .is_some());
        app.remote.access.set_enabled(false);
        std::fs::remove_dir_all(root).unwrap();
    }
}
