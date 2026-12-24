//! Remote authentication and TLS identity. This module does not authenticate local
//! administrators or accept the desktop master credential.
//!
//! Storage must protect the private key from other users and atomically
//! initialize an identity across processes. A client that joined, or whose rights
//! the owner chose, keeps its token until it is removed. One that only signed in
//! keeps it for a day, so that a restart during a show does not end it. Only a hash
//! is stored. A listener must use
//! TLS, authenticate every remote request, and close active connections when a
//! client is revoked or remote access is disabled.

mod devices;
mod roles;

pub(crate) use roles::{start_read_only, NEW_CLIENTS};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{atomic::Ordering::SeqCst, Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

/// DER-encoded certificate and PKCS#8 private key. Never log this value.
#[derive(Clone)]
pub struct TlsIdentity {
    pub certificate_der: Vec<u8>,
    pub private_key_der: Vec<u8>,
}

/// The implementation must keep the key private and atomically return the same
/// identity to concurrent initializers. It must propagate storage failures.
pub trait IdentityStorage {
    fn load_or_create(
        &self,
        create: &mut dyn FnMut() -> anyhow::Result<TlsIdentity>,
    ) -> anyhow::Result<TlsIdentity>;
}

/// Private on-disk TLS identity, atomically initialized across processes.
pub struct FileIdentity(pub std::path::PathBuf);
impl IdentityStorage for FileIdentity {
    fn load_or_create(
        &self,
        create: &mut dyn FnMut() -> anyhow::Result<TlsIdentity>,
    ) -> anyhow::Result<TlsIdentity> {
        let read = || -> anyhow::Result<TlsIdentity> {
            let value: serde_json::Value = serde_json::from_slice(&std::fs::read(&self.0)?)?;
            let bytes = |key: &str| -> anyhow::Result<Vec<u8>> {
                value[key]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("Invalid server identity"))?
                    .iter()
                    .map(|v| {
                        v.as_u64()
                            .filter(|n| *n <= 255)
                            .map(|n| n as u8)
                            .ok_or_else(|| anyhow::anyhow!("Invalid server identity"))
                    })
                    .collect()
            };
            Ok(TlsIdentity {
                certificate_der: bytes("certificate")?,
                private_key_der: bytes("private_key")?,
            })
        };
        match std::fs::metadata(&self.0) {
            Ok(_) => return read(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let parent = self
            .0
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid identity path"))?;
        std::fs::create_dir_all(parent)?;
        let identity = create()?;
        let temporary = parent.join(format!(".remote-identity-{}", random_hex(12)?));
        let result = (|| -> anyhow::Result<()> {
            use std::io::Write;
            let mut file = create_private(&temporary)?;
            file.write_all(&serde_json::to_vec(&serde_json::json!({"certificate":identity.certificate_der,"private_key":identity.private_key_der}))?)?;
            file.sync_all()?;
            match std::fs::hard_link(&temporary, &self.0) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(e) => Err(e.into()),
            }
        })();
        let _ = std::fs::remove_file(&temporary);
        result?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        read()
    }
}

/// Create a new file readable only by its owner.
fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// A bearer credential returned exactly once to a newly paired client.
pub struct ClientCredential {
    pub client_id: String,
    pub bearer_token: String,
}

struct Pending {
    secret: String,
    expires: Instant,
    /// The role chosen for it. `None` is the default of new clients.
    grant: Option<openfader_engine::engine::HostGrant>,
}
#[derive(Default)]
struct State {
    enabled: bool,
    pending: Option<Pending>,
    /// How many clients joined with a one-time secret.
    paired: u64,
    clients: HashMap<String, Client>,
    password: Option<Password>,
    /// The addresses that gave a wrong password lately.
    waits: HashMap<Option<IpAddr>, Wait>,
    read_only_default: bool,
    access_revision: u64,
}

impl State {
    /// Without a password anyone on the network can sign in again and again.
    /// One that nobody decided about goes first, then the one that has been away
    /// for longest. A device that is kept stays.
    fn make_room(&mut self) {
        const MOST: usize = 256;
        let sign_ins = self.clients.values().filter(|c| c.device.is_none()).count();
        if sign_ins < MOST {
            return;
        }
        let away = self
            .clients
            .iter()
            .filter(|(_, client)| client.device.is_none() && client.actors.is_empty())
            .min_by_key(|(_, client)| (!client.waiting, client.seen))
            .map(|(id, _)| id.clone());
        if let Some(client) = away.and_then(|id| self.clients.remove(&id)) {
            client.active.send_replace(false);
        }
    }
}

/// How long an address has to wait before it can sign in again.
struct Wait {
    until: Instant,
    /// How often in a row its password was wrong.
    wrong: u32,
}
impl Wait {
    /// After this time without another try it begins anew.
    const FORGET: Duration = Duration::from_secs(600);

    /// A person may mistype a few times. A program that tries one password
    /// after the other soon waits for half a minute each time.
    fn pause(wrong: u32) -> Duration {
        Duration::from_secs(1 << wrong.saturating_sub(5).min(5)).min(Duration::from_secs(30))
    }
}

#[derive(Clone)]
struct Password {
    salt: [u8; 32],
    hash: [u8; 32],
}
impl Password {
    fn new(value: &str) -> anyhow::Result<Self> {
        let mut salt = [0; 32];
        getrandom::fill(&mut salt).map_err(|_| anyhow::anyhow!("OS randomness unavailable"))?;
        let mut hash = [0; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            std::num::NonZeroU32::new(600_000).unwrap(),
            &salt,
            value.as_bytes(),
            &mut hash,
        );
        Ok(Self { salt, hash })
    }
    fn verify(&self, value: &str) -> bool {
        ring::pbkdf2::verify(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            std::num::NonZeroU32::new(600_000).unwrap(),
            &self.salt,
            value.as_bytes(),
            &self.hash,
        )
        .is_ok()
    }
}

/// One continuous full-access grant. Only its authenticated client owns the
/// strong reference. Pending requests never retain credentials or keep the
/// grant alive. A replacement client or a later upgrade gets a new identity.
#[derive(Clone)]
pub(crate) struct RecorderPermit {
    grant: Weak<()>,
    /// Set when the microphone must stay allowed as well.
    host: Option<Weak<crate::RemoteHost>>,
}
impl RecorderPermit {
    pub(crate) fn current(&self) -> bool {
        self.grant.strong_count() != 0
    }
    pub(crate) fn with_microphone(mut self, host: &Arc<crate::RemoteHost>) -> Self {
        self.host = Some(Arc::downgrade(host));
        self
    }
    /// Why the client may no longer turn on what it asked for.
    pub(crate) fn withdrawn(&self) -> Option<&'static str> {
        if !self.current() {
            return Some(ACCESS_WITHDRAWN);
        }
        let allowed = self.host.as_ref().is_none_or(|host| {
            host.upgrade()
                .is_some_and(|host| host.microphone_authorized.load(SeqCst))
        });
        (!allowed).then_some(MICROPHONE_WITHDRAWN)
    }
}
pub(crate) const ACCESS_WITHDRAWN: &str = "Full access was taken away while a live insert was starting, so all live inserts were turned off.";
pub(crate) const MICROPHONE_WITHDRAWN: &str = "Microphone access was taken away while a live insert was starting, so all live inserts were turned off.";
impl PartialEq for RecorderPermit {
    fn eq(&self, other: &Self) -> bool {
        self.grant.ptr_eq(&other.grant)
    }
}

/// Where a client that signs in keeps its token for the next time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keeper {
    App,
    Browser,
}

struct Client {
    recorder_grant: Arc<()>,
    token_hash: [u8; 32],
    /// The name of a device that a restart keeps.
    device: Option<String>,
    /// A browser that is kept has its token in a cookie.
    browser: bool,
    /// Where a sign-in has its token. It is kept for a day, and for good once
    /// the owner has chosen its rights.
    keeper: Option<Keeper>,
    grant: openfader_engine::engine::HostGrant,
    /// The owner has not decided yet what it may do.
    waiting: bool,
    /// What a sign-in calls itself.
    label: Option<String>,
    actors: std::collections::HashSet<String>,
    /// When it was last connected, in seconds since 1970.
    seen: Option<u64>,
    active: tokio::sync::watch::Sender<bool>,
    /// Dropped when its rights are limited or it is sent away. What it asked for
    /// may still run then, although its connection is gone.
    rights: tokio::sync::watch::Sender<()>,
}

impl Client {
    fn new(
        token_hash: [u8; 32],
        grant: openfader_engine::engine::HostGrant,
        device: Option<String>,
    ) -> Self {
        Self {
            recorder_grant: Arc::new(()),
            token_hash,
            device,
            browser: false,
            keeper: None,
            grant,
            waiting: false,
            label: None,
            actors: Default::default(),
            seen: None,
            active: tokio::sync::watch::channel(true).0,
            rights: tokio::sync::watch::channel(()).0,
        }
    }
    /// Whether it is the client that [keeper] has [token] of.
    fn is_kept_by(&self, keeper: Keeper, token: &str) -> bool {
        let own = match &self.device {
            Some(_) if self.browser => Some(Keeper::Browser),
            Some(_) => Some(Keeper::App),
            None => self.keeper,
        };
        own == Some(keeper) && self.has_token(token)
    }
    /// Whether it still is a client after a restart.
    fn is_stored(&self) -> bool {
        self.device.is_some() || self.keeper.is_some()
    }
    /// A sign-in that nobody has used for a day.
    fn has_ended(&self) -> bool {
        self.device.is_none() && self.actors.is_empty() && !devices::lately(self.seen)
    }
    fn has_token(&self, token: &str) -> bool {
        bool::from(self.token_hash.ct_eq(&hash_token(token)))
    }
    /// Ends what is open. The device can connect again.
    fn disconnect(&mut self) {
        self.active.send_replace(false);
        let (browser, waiting, keeper) = (self.browser, self.waiting, self.keeper);
        let label = self.label.take();
        let seen = if self.actors.is_empty() {
            self.seen
        } else {
            devices::now()
        };
        *self = Self::new(self.token_hash, self.grant.clone(), self.device.take());
        self.browser = browser;
        self.waiting = waiting;
        self.keeper = keeper;
        self.label = label;
        self.seen = seen;
    }
}

pub struct RemoteAccess {
    identity: TlsIdentity,
    state: Mutex<State>,
    /// One password is checked at a time, and nothing else waits for that.
    checking: Mutex<()>,
    /// The connection of each window that names itself. An entry goes when its
    /// receiver is gone and another one opens.
    pages: Mutex<HashMap<(String, String), tokio::sync::oneshot::Sender<()>>>,
    password_file: Option<std::path::PathBuf>,
    access_marker: Option<std::path::PathBuf>,
    devices_file: Option<std::path::PathBuf>,
    /// The last write of the devices file failed.
    unsaved: std::sync::atomic::AtomicBool,
}

fn random_hex(bytes: usize) -> anyhow::Result<String> {
    let mut data = vec![0; bytes];
    getrandom::fill(&mut data).map_err(|e| anyhow::anyhow!("OS randomness unavailable: {e}"))?;
    Ok(hex(&data))
}
fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        write!(out, "{byte:02x}").expect("writing to String cannot fail");
    }
    out
}
/// Enough for a token, which is 32 random bytes.
fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}
fn matches_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
impl RemoteAccess {
    pub fn new(storage: &impl IdentityStorage) -> anyhow::Result<Self> {
        let identity = storage.load_or_create(&mut || {
            let generated = rcgen::generate_simple_self_signed(vec!["localhost".into()])?;
            Ok(TlsIdentity {
                certificate_der: generated.cert.der().to_vec(),
                private_key_der: generated.signing_key.serialize_der(),
            })
        })?;
        Ok(Self {
            identity,
            state: Mutex::new(State::default()),
            checking: Mutex::new(()),
            pages: Mutex::default(),
            password_file: None,
            access_marker: None,
            devices_file: None,
            unsaved: Default::default(),
        })
    }
    pub fn with_password_file(mut self, path: std::path::PathBuf) -> anyhow::Result<Self> {
        match std::fs::read(&path) {
            Ok(bytes) => {
                let value: serde_json::Value = serde_json::from_slice(&bytes)?;
                let password = if value["password_required"] == false {
                    None
                } else {
                    let read_bytes = |key: &str| -> anyhow::Result<Vec<u8>> {
                        let rows = value[key].as_array().ok_or_else(|| {
                            anyhow::anyhow!("Invalid server password configuration")
                        })?;
                        rows.iter()
                            .map(|v| {
                                v.as_u64()
                                    .filter(|n| *n <= 255)
                                    .map(|n| n as u8)
                                    .ok_or_else(|| {
                                        anyhow::anyhow!("Invalid server password configuration")
                                    })
                            })
                            .collect()
                    };
                    let salt: [u8; 32] = read_bytes("salt")?
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("Invalid password salt"))?;
                    let hash: [u8; 32] = read_bytes("hash")?
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("Invalid password hash"))?;
                    Some(Password { salt, hash })
                };
                self.state.get_mut().unwrap().password = password;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        self.password_file = Some(path);
        Ok(self)
    }
    pub fn password_required(&self) -> bool {
        self.state.lock().unwrap().password.is_some()
    }
    pub fn set_password(&self, value: &str) -> anyhow::Result<()> {
        anyhow::ensure!(value.len() <= 1024, "Password is too long");
        let password = if value.is_empty() {
            None
        } else {
            Some(Password::new(value)?)
        };
        let path = self
            .password_file
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Persistent server settings are unavailable"))?;
        let mut state = self.state.lock().unwrap();
        let document = match &password {
            Some(p) => {
                serde_json::json!({"password_required":true,"salt":p.salt.to_vec(),"hash":p.hash.to_vec()})
            }
            None => serde_json::json!({"password_required":false}),
        };
        devices::write_private(path, &document)?;
        // Its limited clients could come back as new ones without a password.
        if password.is_none() && state.clients.values().any(|c| !c.grant.is_full()) {
            self.set_default(&mut state, true)?;
        }
        state.password = password;
        state.pending = None;
        state.waits.clear();
        for client in state.clients.values() {
            client.active.send_replace(false);
        }
        state.clients.clear();
        state.access_revision += 1;
        self.save_devices(&state)
    }
    /// Whether [value] is the password now, so setting it changes nothing.
    pub fn is_password(&self, value: &str) -> bool {
        let password = self.state.lock().unwrap().password.clone();
        match password {
            Some(password) => password.verify(value),
            None => value.is_empty(),
        }
    }
    pub fn connect(&self, password: &str) -> anyhow::Result<ClientCredential> {
        self.connect_from(None, password, None, None)
    }
    /// A wrong password makes only its own [address] wait. A client that sends
    /// the token it was given before goes on as the same one. A name proves
    /// nothing.
    pub(crate) fn connect_from(
        &self,
        address: Option<IpAddr>,
        password: &str,
        name: Option<&str>,
        kept: Option<(Keeper, &str)>,
    ) -> anyhow::Result<ClientCredential> {
        anyhow::ensure!(password.len() <= 1024, "invalid password");
        let asked = {
            let mut state = self.state.lock().unwrap();
            anyhow::ensure!(state.enabled, "remote access disabled");
            let now = Instant::now();
            state.waits.retain(|_, wait| now < wait.until + Wait::FORGET);
            let wrong = match state.waits.get(&address) {
                Some(wait) if now < wait.until => anyhow::bail!("retry later"),
                Some(wait) => wait.wrong,
                None => 0,
            };
            let asked = state.password.clone();
            if asked.is_some() {
                // Counts as wrong until it proves right.
                let wrong = wrong.saturating_add(1);
                let until = now + Wait::pause(wrong);
                state.waits.insert(address, Wait { until, wrong });
            }
            asked
        };
        let right = asked.as_ref().is_none_or(|asked| {
            let _one = self.checking.lock().unwrap();
            asked.verify(password)
        });
        let mut state = self.state.lock().unwrap();
        if !right {
            if let Some(wait) = state.waits.get_mut(&address) {
                wait.until = Instant::now() + Wait::pause(wait.wrong);
            }
            anyhow::bail!("invalid password");
        }
        state.waits.remove(&address);
        // It can have changed while this one was checked.
        anyhow::ensure!(
            state.password.as_ref().map(|p| p.hash) == asked.map(|p| p.hash),
            "invalid password"
        );
        anyhow::ensure!(state.enabled, "remote access disabled");
        if let Some((keeper, token)) = kept {
            let mut clients = state.clients.iter();
            if let Some((id, _)) = clients.find(|(_, client)| client.is_kept_by(keeper, token)) {
                return Ok(ClientCredential {
                    client_id: id.clone(),
                    bearer_token: token.to_owned(),
                });
            }
        }
        let client_id = random_hex(16)?;
        let bearer_token = random_hex(32)?;
        let grant = state.initial_grant();
        state.access_revision += 1;
        let mut client = Client::new(hash_token(&bearer_token), grant, None);
        client.waiting = !client.grant.is_full();
        client.label = name
            .filter(|n| !n.trim().is_empty())
            .map(devices::plain_name);
        client.keeper = kept.map(|(keeper, _)| keeper);
        client.seen = devices::now();
        state.clients.retain(|_, client| !client.has_ended());
        state.make_room();
        state.clients.insert(client_id.clone(), client);
        if let Err(error) = self.save_devices(&state) {
            eprintln!("openfader-serve: a restart will end this sign-in: {error}");
        }
        Ok(ClientCredential {
            client_id,
            bearer_token,
        })
    }
    pub fn tls_identity(&self) -> &TlsIdentity {
        &self.identity
    }
    /// Lowercase hexadecimal SHA-256 of the certificate DER.
    pub fn fingerprint(&self) -> String {
        hex(&Sha256::digest(&self.identity.certificate_der))
    }
    pub fn is_enabled(&self) -> bool {
        self.state.lock().unwrap().enabled
    }
    /// Disabling closes every connection, ends the sign-ins that nobody decided
    /// about and invalidates any pending pairing. Kept devices stay.
    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.state.lock().unwrap();
        state.enabled = enabled;
        if !enabled {
            state.pending = None;
            state.clients.retain(|_, client| {
                client.disconnect();
                client.device.is_some()
            });
            state.access_revision += 1;
            // Only when they were last here can be lost.
            let _ = self.save_devices(&state);
        }
    }
    /// The host quits. Every connection ends, and whoever was here can come back
    /// when it starts again.
    pub(crate) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.enabled = false;
        state.pending = None;
        for client in state.clients.values_mut() {
            client.disconnect();
        }
        if let Err(error) = self.save_devices(&state) {
            eprintln!("openfader-serve: could not save the devices: {error}");
        }
    }
    /// Replaces the pending secret. Zero duration is rejected.
    pub fn begin_pairing(&self, lifetime: Duration) -> anyhow::Result<String> {
        self.begin_pairing_as(lifetime, None)
    }
    pub(crate) fn begin_pairing_as(
        &self,
        lifetime: Duration,
        grant: Option<openfader_engine::engine::HostGrant>,
    ) -> anyhow::Result<String> {
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(state.enabled, "remote access disabled");
        anyhow::ensure!(!lifetime.is_zero(), "pairing lifetime must be positive");
        let expires = Instant::now()
            .checked_add(lifetime)
            .ok_or_else(|| anyhow::anyhow!("pairing lifetime too long"))?;
        let secret = random_hex(32)?;
        state.pending = Some(Pending {
            secret: secret.clone(),
            expires,
            grant,
        });
        Ok(secret)
    }
    pub(crate) fn end_pairing(&self) {
        self.state.lock().unwrap().pending = None;
    }
    pub(crate) fn paired(&self) -> u64 {
        self.state.lock().unwrap().paired
    }
    /// A successful exchange consumes the secret atomically.
    pub fn exchange(&self, secret: &str) -> anyhow::Result<ClientCredential> {
        self.exchange_as(secret, None)
    }
    /// A client that gives its name is kept until the owner removes it. One
    /// from before that ends with the host.
    pub(crate) fn exchange_as(
        &self,
        secret: &str,
        name: Option<&str>,
    ) -> anyhow::Result<ClientCredential> {
        self.exchange_for(secret, name, false)
    }
    /// A code that was read with a camera opens a page without encryption, so
    /// full access is never given this way.
    pub(crate) fn exchange_in_browser(
        &self,
        secret: &str,
        name: &str,
    ) -> anyhow::Result<ClientCredential> {
        self.exchange_for(secret, Some(name), true)
    }
    fn exchange_for(
        &self,
        secret: &str,
        name: Option<&str>,
        browser: bool,
    ) -> anyhow::Result<ClientCredential> {
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(state.enabled, "remote access disabled");
        let valid = state
            .pending
            .as_ref()
            .is_some_and(|p| Instant::now() < p.expires && matches_secret(&p.secret, secret));
        anyhow::ensure!(valid, "invalid or expired pairing secret");
        let limited = state
            .pending
            .as_ref()
            .and_then(|p| p.grant.as_ref())
            .is_some_and(|grant| !grant.is_full());
        anyhow::ensure!(!browser || limited, "this code is for the app");
        let device = name
            .filter(|_| self.devices_file.is_some())
            .map(devices::plain_name);
        anyhow::ensure!(
            device.is_none() || self.room_for_device(&state),
            "too many devices"
        );
        let client_id = random_hex(16)?;
        let bearer_token = random_hex(32)?;
        let (grant, chosen) = match state.pending.take().and_then(|p| p.grant) {
            Some(grant) => {
                self.guard_new_clients(&mut state, &grant)?;
                (grant, true)
            }
            None => (state.initial_grant(), false),
        };
        let lasting = device.is_some();
        let mut client = Client::new(hash_token(&bearer_token), grant, device);
        client.browser = browser;
        client.waiting = !chosen && !client.grant.is_full();
        client.seen = devices::now();
        state.clients.insert(client_id.clone(), client);
        if lasting {
            if let Err(error) = self.save_devices(&state) {
                state.clients.remove(&client_id);
                return Err(error);
            }
        }
        state.paired += 1;
        state.access_revision += 1;
        Ok(ClientCredential {
            client_id,
            bearer_token,
        })
    }
    /// Notes the connection of a window of the client. The result resolves when
    /// the same window opens another one.
    pub(crate) fn open_page(&self, id: &str, page: &str) -> tokio::sync::oneshot::Receiver<()> {
        let (current, replaced) = tokio::sync::oneshot::channel();
        let mut pages = self.pages.lock().unwrap();
        pages.retain(|_, open| !open.is_closed());
        // Dropping the one from before ends its connection.
        pages.insert((id.to_owned(), page.to_owned()), current);
        replaced
    }
    /// The clients that have their token in a cookie.
    pub(crate) fn browsers(&self) -> std::collections::HashSet<String> {
        let state = self.state.lock().unwrap();
        let joined = state.clients.iter().filter(|(_, client)| {
            client.browser || client.keeper == Some(Keeper::Browser)
        });
        joined.map(|(id, _)| id.clone()).collect()
    }
    /// Returns the client ID for a valid remote bearer token.
    pub fn authenticate(&self, token: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            return None;
        }
        state
            .clients
            .iter()
            .find(|(_, candidate)| candidate.has_token(token))
            .map(|(id, _)| id.clone())
    }
    /// Atomically authenticate and subscribe to revocation or disable.
    /// A connection must terminate when the receiver changes to false.
    pub fn authenticate_connection(
        &self,
        token: &str,
    ) -> Option<(String, tokio::sync::watch::Receiver<bool>)> {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            return None;
        }
        state
            .clients
            .iter()
            .find(|(_, client)| client.has_token(token))
            .map(|(id, client)| (id.clone(), client.active.subscribe()))
    }
    pub fn clients(&self) -> Vec<String> {
        let mut clients: Vec<_> = self.state.lock().unwrap().clients.keys().cloned().collect();
        clients.sort();
        clients
    }
    pub fn revoke(&self, client_id: &str) -> bool {
        self.remove(client_id).unwrap_or(true)
    }
    /// The client is out at once. An error means that a restart would bring a
    /// joined device back.
    pub(crate) fn remove(&self, client_id: &str) -> anyhow::Result<bool> {
        let mut state = self.state.lock().unwrap();
        let Some(client) = state.clients.remove(client_id) else {
            return Ok(false);
        };
        state.access_revision += 1;
        client.active.send_replace(false);
        if client.is_stored() {
            self.save_devices(&state)?;
        }
        Ok(true)
    }
    /// Ends a sign-in, or closes the connections of a joined device.
    pub(crate) fn end_session(&self, client_id: &str) {
        let mut state = self.state.lock().unwrap();
        match state.clients.get_mut(client_id) {
            Some(client) if client.device.is_some() => client.disconnect(),
            Some(client) => {
                client.active.send_replace(false);
                state.clients.remove(client_id);
            }
            None => return,
        }
        state.access_revision += 1;
        let _ = self.save_devices(&state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[derive(Default)]
    struct Storage(Mutex<Option<TlsIdentity>>);
    impl IdentityStorage for Storage {
        fn load_or_create(
            &self,
            create: &mut dyn FnMut() -> anyhow::Result<TlsIdentity>,
        ) -> anyhow::Result<TlsIdentity> {
            let mut value = self.0.lock().unwrap();
            if value.is_none() {
                *value = Some(create()?);
            }
            Ok(value.as_ref().unwrap().clone())
        }
    }
    #[test]
    fn pairing_revoke_disable_and_reload() {
        let storage = Storage::default();
        let service = RemoteAccess::new(&storage).unwrap();
        assert_eq!(
            service.fingerprint(),
            RemoteAccess::new(&storage).unwrap().fingerprint()
        );
        assert!(!service.is_enabled());
        assert!(service.begin_pairing(Duration::from_secs(1)).is_err());
        service.set_enabled(true);
        let secret = service.begin_pairing(Duration::from_secs(10)).unwrap();
        let client = service.exchange(&secret).unwrap();
        assert!(service.exchange(&secret).is_err());
        assert_eq!(
            service.authenticate(&client.bearer_token),
            Some(client.client_id.clone())
        );
        assert_eq!(service.clients().len(), 1);
        assert!(service.revoke(&client.client_id));
        assert!(service.authenticate(&client.bearer_token).is_none());
        let secret = service.begin_pairing(Duration::from_secs(10)).unwrap();
        service.set_enabled(false);
        service.set_enabled(true);
        assert!(service.exchange(&secret).is_err());
    }
    #[tokio::test]
    async fn connection_subscription_closes_on_revoke_and_disable() {
        let service = RemoteAccess::new(&Storage::default()).unwrap();
        service.set_enabled(true);
        let secret = service.begin_pairing(Duration::from_secs(10)).unwrap();
        let client = service.exchange(&secret).unwrap();
        let (_, mut active) = service
            .authenticate_connection(&client.bearer_token)
            .unwrap();
        assert!(service.revoke(&client.client_id));
        active.changed().await.unwrap();
        assert!(!*active.borrow());
        assert!(service
            .authenticate_connection(&client.bearer_token)
            .is_none());
        let secret = service.begin_pairing(Duration::from_secs(10)).unwrap();
        let client = service.exchange(&secret).unwrap();
        let (_, mut active) = service
            .authenticate_connection(&client.bearer_token)
            .unwrap();
        service.set_enabled(false);
        active.changed().await.unwrap();
        assert!(!*active.borrow());
    }
    #[test]
    fn expiry_and_concurrent_exchange() {
        let service = Arc::new(RemoteAccess::new(&Storage::default()).unwrap());
        service.set_enabled(true);
        let secret = service.begin_pairing(Duration::from_secs(1)).unwrap();
        service
            .state
            .lock()
            .unwrap()
            .pending
            .as_mut()
            .unwrap()
            .expires = Instant::now();
        assert!(service.exchange(&secret).is_err());
        let secret = service.begin_pairing(Duration::from_secs(10)).unwrap();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let s = service.clone();
                let secret = secret.clone();
                std::thread::spawn(move || s.exchange(&secret).is_ok())
            })
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|success| *success)
                .count(),
            1
        );
    }
    #[test]
    fn a_joined_device_keeps_its_role_until_it_is_removed() {
        let root = std::env::temp_dir().join(format!("openfader-devices-{}", random_hex(8).unwrap()));
        let file = root.join("devices.json");
        let storage = Storage::default();
        let start = || {
            let service = RemoteAccess::new(&storage)
                .unwrap()
                .with_devices_file(file.clone())
                .unwrap();
            service.set_enabled(true);
            service
        };
        let service = start();
        let grant = openfader_engine::engine::HostGrant::read_only();
        let secret = service
            .begin_pairing_as(Duration::from_secs(10), Some(grant))
            .unwrap();
        let device = service.exchange_as(&secret, Some("Stage\n phone")).unwrap();
        let signed_in = service.connect("").unwrap();
        service.set_enabled(false);
        assert!(service.authenticate(&device.bearer_token).is_none());
        let stored = std::fs::read_to_string(&file).unwrap();
        assert!(!stored.contains(&device.bearer_token));

        let service = start();
        assert!(service.authenticate(&signed_in.bearer_token).is_none());
        assert_eq!(
            service.authenticate(&device.bearer_token),
            Some(device.client_id.clone())
        );
        assert!(service.recorder_permit(&device.bearer_token).is_none());
        assert!(service.remove(&device.client_id).unwrap());
        assert!(service.authenticate(&device.bearer_token).is_none());
        assert!(start().authenticate(&device.bearer_token).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
