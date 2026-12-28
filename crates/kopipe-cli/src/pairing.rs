//! Connects two computers from the settings window, without typing a key.
//!
//! A computer listens only while its sync settings are open. Both people-facing screens show the
//! same six digits, and nothing is sent or changed until both are approved.

use crate::http_util::{
    HttpClientRequest, http_request, read_http_request, write_http_read_error, write_json_bytes,
    write_json_response,
};
use anyhow::{Context, Result, bail, ensure};
use kopipe_core::{
    NearbyMachine, NearbyState, SetupFailure, SetupOutcome, SetupPlan, SetupRequest, SetupStage,
    SyncConfig, SyncRole, TailscalePeer, TailscaleStatus,
};
use kopipe_store::key_store::{encode_hex, generate_random_key};
use kopipe_store::pairing_crypto::{PairingChannel, PairingReveal, PairingSecret};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Next to the sync hub (7384) and the MCP server (7385).
pub const PAIRING_PORT: u16 = 7386;
const VISIBLE_FOR: Duration = Duration::from_secs(8);
const REQUEST_TTL: Duration = Duration::from_secs(180);
const REVEAL_TTL: Duration = Duration::from_secs(10);
const SCAN_EVERY: Duration = Duration::from_secs(4);
const MAX_BODY: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub name: String,
    /// MagicDNS name, or the IP address without one. Goes into `sync.hub`.
    pub address: String,
}

/// What pairing needs from the daemon.
pub trait PairingHost: Send + Sync + 'static {
    fn pairing(&self) -> &Pairing;
    fn sync_config(&self) -> SyncConfig;
    fn has_sync_key(&self) -> bool;
    /// Return the Sync Key for the other computer. Creates one only when none exists.
    fn shared_key(&self) -> Result<String>;
    /// Whether [`PairingHost::apply`] could save now.
    fn check(&self) -> Result<()>;
    fn apply(&self, sync: SyncConfig, key: Option<&str>, send_existing: bool) -> Result<()>;
}

pub fn setup_stage(sync: &SyncConfig) -> SetupStage {
    match sync.role {
        _ if !sync.enabled => SetupStage::New,
        SyncRole::Hub if sync.relay_only => SetupStage::Relay,
        SyncRole::Client if sync.hub.trim().is_empty() => SetupStage::New,
        _ => SetupStage::Member,
    }
}

fn plan_fits(plan: SetupPlan, asking: SetupStage, answering: SetupStage) -> bool {
    use SetupStage::{Member, New};
    match plan {
        SetupPlan::PeerHub | SetupPlan::PeerRelay => (asking, answering) == (New, New),
        SetupPlan::PeerClient => asking != SetupStage::Relay && answering == New,
        SetupPlan::Join => (asking, answering) == (New, Member),
    }
}

/// Sent encrypted by the computer that holds the setup.
#[derive(Serialize, Deserialize)]
struct Grant {
    key: Option<String>,
    /// `None` means the sender itself.
    hub: Option<String>,
    port: u16,
    auth_token: String,
}

#[derive(Serialize, Deserialize)]
struct Hello {
    app: String,
    version: u32,
    stage: SetupStage,
}

const APP: &str = "kopipe-setup";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct StartRequest {
    version: u32,
    plan: SetupPlan,
    commitment: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct Reveal {
    id: String,
    public: [u8; 32],
    salt: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct Finish {
    id: String,
    /// Empty to ask whether the other person has approved.
    sealed: Vec<u8>,
}

enum Step {
    /// The answering side waits for the reveal that matches this commitment.
    Committed { secret: Option<PairingSecret>, commitment: [u8; 32] },
    /// The asking side has not heard back yet.
    Starting,
    Coded(Arc<PairingChannel>),
}

struct Session {
    id: String,
    peer: Peer,
    plan: SetupPlan,
    incoming: bool,
    replaces_key: bool,
    since: Instant,
    step: Step,
    confirmed: bool,
    send_existing: bool,
    applying: bool,
}

impl Session {
    fn expired(&self) -> bool {
        let ttl = match self.step {
            Step::Committed { .. } => REVEAL_TTL,
            _ => REQUEST_TTL,
        };
        !self.applying && self.since.elapsed() > ttl
    }
}

#[derive(Default)]
struct Inner {
    last_poll: Option<Instant>,
    serving: bool,
    listening: bool,
    tailscale: Option<TailscaleStatus>,
    machines: Vec<NearbyMachine>,
    session: Option<Session>,
    outcome: Option<SetupOutcome>,
    /// The last answer, for a computer that asks again because it never arrived.
    answered: Option<(String, Vec<u8>)>,
}

#[derive(Default)]
pub struct Pairing {
    inner: Mutex<Inner>,
    connections: AtomicUsize,
    scanning: AtomicBool,
}

pub struct PairingView {
    pub visible: bool,
    pub machines: Vec<NearbyMachine>,
    pub request: Option<SetupRequest>,
    pub outcome: Option<SetupOutcome>,
}

fn peer_of(node: &TailscalePeer) -> Peer {
    let dns = node.dns_name.trim_end_matches('.');
    let ip = node.tailscale_ips.first().map_or("", String::as_str);
    let address = if dns.is_empty() { ip } else { dns };
    // Phones all report "localhost", so prefer the name that Tailscale shows.
    let name = dns.split('.').next().filter(|name| !name.is_empty());
    Peer {
        name: name.unwrap_or(&node.host_name).to_string(),
        address: address.to_string(),
    }
}

fn ipv4_first(node: &TailscalePeer) -> Option<&String> {
    node.tailscale_ips
        .iter()
        .find(|ip| !ip.contains(':'))
        .or(node.tailscale_ips.first())
}

impl Pairing {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if inner.session.as_ref().is_some_and(Session::expired)
            && let Some(session) = inner.session.take()
            && !matches!(session.step, Step::Committed { .. })
        {
            inner.outcome = Some(SetupOutcome::Failed {
                peer: session.peer.name,
                reason: SetupFailure::TimedOut,
                detail: String::new(),
            });
        }
        inner
    }

    pub fn view(&self) -> PairingView {
        let inner = self.lock();
        let request = inner.session.as_ref().and_then(|session| {
            let code = match &session.step {
                Step::Coded(channel) => channel.code().to_string(),
                Step::Starting => String::new(),
                Step::Committed { .. } => return None,
            };
            Some(SetupRequest {
                peer: session.peer.name.clone(),
                plan: session.plan,
                incoming: session.incoming,
                code,
                confirmed: session.confirmed,
                replaces_key: session.replaces_key,
            })
        });
        PairingView {
            visible: inner.listening,
            machines: inner.machines.clone(),
            request,
            outcome: inner.outcome.clone(),
        }
    }

    pub fn confirm(&self, code: &str, send_existing: bool) -> Result<()> {
        let mut inner = self.lock();
        let session = inner.session.as_mut().context("this request has ended")?;
        match &session.step {
            Step::Coded(channel) if channel.code() == code => {}
            _ => bail!("this request has changed"),
        }
        // The first answer stands.
        if !session.confirmed {
            session.confirmed = true;
            session.send_existing = send_existing;
        }
        Ok(())
    }

    pub fn cancel(&self) {
        let mut inner = self.lock();
        // A change in progress finishes, so that both computers end up the same.
        if inner.session.as_ref().is_some_and(|session| !session.applying) {
            inner.session = None;
        }
    }

    pub fn dismiss(&self) {
        self.lock().outcome = None;
    }

    fn fail(&self, id: &str, reason: SetupFailure, detail: String) {
        let mut inner = self.lock();
        if let Some(session) = inner.session.take_if(|session| session.id == id) {
            inner.outcome = Some(SetupOutcome::Failed { peer: session.peer.name, reason, detail });
        }
    }

    fn succeed(&self, id: &str, answer: Option<Vec<u8>>) {
        let mut inner = self.lock();
        if let Some(session) = inner.session.take_if(|session| session.id == id) {
            inner.outcome = Some(SetupOutcome::Connected { peer: session.peer.name });
            inner.answered = answer.map(|bytes| (session.id, bytes));
        }
    }
}

fn token() -> Result<String> {
    Ok(encode_hex(&generate_random_key()?))
}

/// Keep this computer visible and look for others. Call it while the sync settings are open.
pub fn poll<H: PairingHost>(host: &Arc<H>) {
    let mut inner = host.pairing().lock();
    inner.last_poll = Some(Instant::now());
    if !std::mem::replace(&mut inner.serving, true) {
        let host = host.clone();
        thread::spawn(move || {
            while_open(&host);
            let mut inner = host.pairing().lock();
            inner.serving = false;
            inner.listening = false;
        });
    }
}

fn is_open(inner: &Inner) -> bool {
    inner.session.is_some() || inner.last_poll.is_some_and(|at| at.elapsed() < VISIBLE_FOR)
}

fn while_open<H: PairingHost>(host: &Arc<H>) {
    let mut listener: Option<TcpListener> = None;
    let mut last_scan: Option<Instant> = None;
    loop {
        if !is_open(&host.pairing().lock()) {
            return;
        }
        if last_scan.is_none_or(|at| at.elapsed() > SCAN_EVERY)
            && !host.pairing().scanning.swap(true, Ordering::AcqRel)
        {
            last_scan = Some(Instant::now());
            let host = host.clone();
            thread::spawn(move || {
                scan(&host, kopipe_platform::query_tailscale_status());
                host.pairing().scanning.store(false, Ordering::Release);
            });
        }
        // The address changes when Tailscale reconnects.
        let address = host.pairing().lock().tailscale.as_ref().and_then(|status| {
            kopipe_platform::resolve_bind_addr("tailscale", PAIRING_PORT, status).ok()
        });
        if listener.as_ref().and_then(|listener| listener.local_addr().ok()) != address {
            listener = None;
        }
        if listener.is_none() {
            listener = address.and_then(|address| TcpListener::bind(address).ok());
            host.pairing().lock().listening = listener.is_some();
        }
        match &listener {
            Some(listener) => accept_one(host, listener),
            None => thread::sleep(Duration::from_millis(200)),
        }
    }
}

fn accept_one<H: PairingHost>(host: &Arc<H>, listener: &TcpListener) {
    let _ = listener.set_nonblocking(true);
    let Ok((stream, from)) = listener.accept() else {
        thread::sleep(Duration::from_millis(25));
        return;
    };
    let connections = &host.pairing().connections;
    if connections.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
        connections.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let host = host.clone();
    thread::spawn(move || {
        let _ = stream.set_nonblocking(false);
        if let Err(err) = answer(&host, stream, from.ip()) {
            tracing::debug!("pairing connection error: {err:#}");
        }
        host.pairing().connections.fetch_sub(1, Ordering::AcqRel);
    });
}

/// List the computers of the tailnet at once, then fill in which of them are ready.
fn scan<H: PairingHost>(host: &Arc<H>, status: TailscaleStatus) {
    let own_stage = setup_stage(&host.sync_config());
    let nodes: Vec<&TailscalePeer> = status
        .peers
        .iter()
        // kopipe does not run on phones and TVs.
        .filter(|node| !["ios", "android", "tvos"].contains(&node.os.to_ascii_lowercase().as_str()))
        .filter(|node| ipv4_first(node).is_some())
        .collect();
    let mut probes = Vec::new();
    {
        let mut inner = host.pairing().lock();
        let before = std::mem::take(&mut inner.machines);
        for node in nodes {
            let ip = ipv4_first(node).cloned().unwrap_or_default();
            let state = match before.iter().find(|machine| machine.ip == ip) {
                _ if !node.online => NearbyState::Offline,
                Some(machine) if machine.state != NearbyState::Offline => machine.state,
                _ => NearbyState::Checking,
            };
            if node.online {
                probes.push(ip.clone());
            }
            let (name, os) = (peer_of(node).name, node.os.clone());
            inner.machines.push(NearbyMachine { ip, name, os, state });
        }
        inner.tailscale = Some(status);
    }
    // shortcut: a relay cannot add computers, so it does not look for ready ones.
    if own_stage == SetupStage::Relay {
        probes.clear();
    }
    for batch in probes.chunks(16) {
        thread::scope(|scope| {
            for ip in batch {
                scope.spawn(move || {
                    let state = match hello(ip) {
                        Some(stage) => NearbyState::Ready { stage },
                        None => NearbyState::NoReply,
                    };
                    let mut inner = host.pairing().lock();
                    if let Some(machine) = inner.machines.iter_mut().find(|m| m.ip == *ip) {
                        machine.state = state;
                    }
                });
            }
        });
    }
}

fn hello(ip: &str) -> Option<SetupStage> {
    let request = HttpClientRequest::new(ip, PAIRING_PORT, "GET", "/setup")
        .max_response_bytes(MAX_BODY);
    let response = http_request(&request).ok().filter(|response| response.status == 200)?;
    let hello: Hello = serde_json::from_slice(&response.body).ok()?;
    (hello.app == APP && hello.version == VERSION).then_some(hello.stage)
}

fn answer<H: PairingHost>(host: &Arc<H>, mut stream: TcpStream, from: IpAddr) -> Result<()> {
    // Only computers that Tailscale vouches for get an answer.
    let peer = host.pairing().lock().tailscale.as_ref().and_then(|status| {
        let from = from.to_string();
        let node = status.peers.iter().find(|node| node.tailscale_ips.contains(&from))?;
        Some(peer_of(node))
    });
    let Some(peer) = peer else { return Ok(()) };
    let request = match read_http_request(&stream, MAX_BODY) {
        Ok(request) => request,
        Err(err) => return write_http_read_error(&mut stream, &err).map(|_| ()),
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/setup") => {
            let stage = setup_stage(&host.sync_config());
            reply(&mut stream, &Hello { app: APP.into(), version: VERSION, stage })
        }
        ("POST", "/setup/start") => match serde_json::from_slice::<StartRequest>(&request.body) {
            Ok(start) => match accept_start(host, peer, &start)? {
                Ok(reveal) => reply(&mut stream, &reveal),
                Err(reason) => refuse(&mut stream, 409, reason),
            },
            Err(_) => refuse(&mut stream, 400, "bad request"),
        },
        ("POST", "/setup/reveal") => match serde_json::from_slice::<Reveal>(&request.body) {
            Ok(reveal) if accept_reveal(host, &peer, &reveal) => reply(&mut stream, &json!({})),
            _ => refuse(&mut stream, 410, "ended"),
        },
        ("POST", "/setup/finish") => match serde_json::from_slice::<Finish>(&request.body) {
            Ok(finish) => accept_finish(host, &peer, &finish, &mut stream),
            Err(_) => refuse(&mut stream, 400, "bad request"),
        },
        ("POST", "/setup/cancel") => {
            if let Ok(finish) = serde_json::from_slice::<Finish>(&request.body) {
                let mut inner = host.pairing().lock();
                if inner.session.as_ref().is_some_and(|session| {
                    session.incoming
                        && session.id == finish.id
                        && session.peer == peer
                        && !session.applying
                }) {
                    inner.session = None;
                    inner.outcome = Some(SetupOutcome::Failed {
                        peer: peer.name,
                        reason: SetupFailure::Declined,
                        detail: String::new(),
                    });
                }
            }
            reply(&mut stream, &json!({}))
        }
        _ => refuse(&mut stream, 404, "not found"),
    }
}

fn reply(stream: &mut TcpStream, body: &impl Serialize) -> Result<()> {
    write_json_bytes(stream, 200, "OK", &serde_json::to_vec(body)?)
}

fn refuse(stream: &mut TcpStream, status: u16, reason: &str) -> Result<()> {
    write_json_response(stream, status, "Refused", &json!({ "error": reason }))
}

fn accept_start<H: PairingHost>(
    host: &Arc<H>,
    peer: Peer,
    start: &StartRequest,
) -> Result<std::result::Result<Reveal, &'static str>> {
    if start.version != VERSION
        || !plan_fits(start.plan, SetupStage::New, setup_stage(&host.sync_config()))
    {
        return Ok(Err("changed"));
    }
    // The keyring may be slow, so ask before taking the lock.
    let replaces_key = replaces_key(host, start.plan, true);
    let secret = PairingSecret::generate()?;
    let reveal = secret.reveal();
    let id = token()?;
    let mut inner = host.pairing().lock();
    if inner.session.is_some() {
        return Ok(Err("busy"));
    }
    inner.session = Some(Session {
        id: id.clone(),
        peer,
        plan: start.plan,
        incoming: true,
        replaces_key,
        since: Instant::now(),
        step: Step::Committed { secret: Some(secret), commitment: start.commitment },
        confirmed: false,
        send_existing: false,
        applying: false,
    });
    Ok(Ok(Reveal { id, public: reveal.public, salt: reveal.salt }))
}

fn replaces_key<H: PairingHost>(host: &Arc<H>, plan: SetupPlan, incoming: bool) -> bool {
    let receives_key = match plan {
        SetupPlan::PeerHub | SetupPlan::PeerClient => incoming,
        SetupPlan::PeerRelay => false,
        SetupPlan::Join => !incoming,
    };
    receives_key && host.has_sync_key()
}

fn accept_reveal<H: PairingHost>(host: &Arc<H>, peer: &Peer, reveal: &Reveal) -> bool {
    let mut inner = host.pairing().lock();
    let Some(session) = inner
        .session
        .as_mut()
        .filter(|session| session.incoming && session.id == reveal.id && session.peer == *peer)
    else {
        return false;
    };
    let Step::Committed { secret, commitment } = &mut session.step else {
        return false;
    };
    let theirs = PairingReveal { public: reveal.public, salt: reveal.salt };
    let channel = (theirs.commitment() == *commitment)
        .then(|| secret.take())
        .flatten()
        .and_then(|secret| secret.finish(false, theirs, session.plan.as_str()).ok());
    match channel {
        Some(channel) => {
            session.step = Step::Coded(Arc::new(channel));
            session.since = Instant::now();
            inner.outcome = None;
            true
        }
        None => {
            inner.session = None;
            false
        }
    }
}

fn accept_finish<H: PairingHost>(
    host: &Arc<H>,
    peer: &Peer,
    finish: &Finish,
    stream: &mut TcpStream,
) -> Result<()> {
    let (channel, plan, send_existing) = {
        let mut inner = host.pairing().lock();
        if let Some((_, sealed)) = inner.answered.as_ref().filter(|(id, _)| *id == finish.id) {
            let answer = Finish { id: finish.id.clone(), sealed: sealed.clone() };
            drop(inner);
            return reply(stream, &answer);
        }
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|session| session.incoming && session.id == finish.id && session.peer == *peer)
        else {
            drop(inner);
            return refuse(stream, 410, "ended");
        };
        let Step::Coded(channel) = &session.step else {
            drop(inner);
            return refuse(stream, 410, "ended");
        };
        if !session.confirmed || session.applying {
            drop(inner);
            return write_json_response(stream, 202, "Waiting", &json!({}));
        }
        if finish.sealed.is_empty() {
            drop(inner);
            return reply(stream, &json!({}));
        }
        let channel = channel.clone();
        session.applying = true;
        (channel, session.plan, session.send_existing)
    };
    let result = (|| {
        let grant: Option<Grant> = serde_json::from_slice(&channel.open(&finish.sealed)?)?;
        ensure!(
            plan_fits(plan, SetupStage::New, setup_stage(&host.sync_config())),
            "sync settings changed in the meantime"
        );
        let answer = if plan == SetupPlan::Join {
            Some(grant_from(host)?)
        } else {
            let grant = grant.context("the other computer sent no settings")?;
            receive(host, plan, peer, &grant, send_existing)?;
            None
        };
        channel.seal(&serde_json::to_vec(&answer)?)
    })();
    match result {
        Ok(sealed) => {
            host.pairing().succeed(&finish.id, Some(sealed.clone()));
            reply(stream, &Finish { id: finish.id.clone(), sealed })
        }
        Err(err) => {
            host.pairing().fail(&finish.id, SetupFailure::Failed, format!("{err:#}"));
            refuse(stream, 500, "failed")
        }
    }
}

/// The setup of this computer, for another one that becomes a client.
fn grant_from<H: PairingHost>(host: &Arc<H>) -> Result<Grant> {
    let sync = host.sync_config();
    // A fresh key here would match nobody else.
    ensure!(host.has_sync_key(), "this computer has no Sync Key");
    Ok(Grant {
        key: Some(host.shared_key()?),
        hub: (sync.role == SyncRole::Client).then(|| sync.hub.clone()),
        port: sync.port,
        auth_token: sync.auth_token,
    })
}

/// Take the role that people approved on this screen. The other computer cannot choose another one.
fn receive<H: PairingHost>(
    host: &Arc<H>,
    plan: SetupPlan,
    peer: &Peer,
    grant: &Grant,
    send_existing: bool,
) -> Result<()> {
    let mut sync = host.sync_config();
    sync.enabled = true;
    sync.port = grant.port;
    sync.auth_token = grant.auth_token.clone();
    sync.relay_only = plan == SetupPlan::PeerRelay;
    if matches!(plan, SetupPlan::PeerHub | SetupPlan::PeerRelay) {
        sync.role = SyncRole::Hub;
        sync.bind = "tailscale".into();
    } else {
        sync.role = SyncRole::Client;
        sync.hub = grant.hub.clone().unwrap_or_else(|| peer.address.clone());
    }
    if sync.relay_only {
        return host.apply(sync, None, false);
    }
    let key = grant.key.as_deref().context("the other computer sent no Sync Key")?;
    host.apply(sync, Some(key), send_existing)
}

/// Ask a computer from the list. Everything after this shows up in [`Pairing::view`].
pub fn invite<H: PairingHost>(host: &Arc<H>, ip: &str, plan: SetupPlan) -> Result<()> {
    let peer = {
        let inner = host.pairing().lock();
        let status = inner.tailscale.as_ref().context("Tailscale is not ready")?;
        let node = status.peers.iter().find(|node| node.tailscale_ips.iter().any(|own| own == ip));
        peer_of(node.context("this computer is no longer in your tailnet")?)
    };
    invite_at(host, peer, SocketAddr::new(ip.parse()?, PAIRING_PORT), plan)
}

fn invite_at<H: PairingHost>(
    host: &Arc<H>,
    peer: Peer,
    address: SocketAddr,
    plan: SetupPlan,
) -> Result<()> {
    let id = token()?;
    let replaces_key = replaces_key(host, plan, false);
    {
        let mut inner = host.pairing().lock();
        ensure!(inner.session.is_none(), "another request is open");
        inner.outcome = None;
        inner.session = Some(Session {
            id: id.clone(),
            peer: peer.clone(),
            plan,
            incoming: false,
            replaces_key,
            since: Instant::now(),
            step: Step::Starting,
            confirmed: false,
            send_existing: false,
            applying: false,
        });
    }
    let host = host.clone();
    thread::spawn(move || {
        if let Err((reason, err)) = ask(&host, &id, &peer, address, plan) {
            host.pairing().fail(&id, reason, format!("{err:#}"));
        }
    });
    Ok(())
}

type Asked<T> = std::result::Result<T, (SetupFailure, anyhow::Error)>;

fn failed(err: impl Into<anyhow::Error>) -> (SetupFailure, anyhow::Error) {
    (SetupFailure::Failed, err.into())
}

fn post(address: SocketAddr, path: &str, body: &impl Serialize) -> Asked<(u16, Vec<u8>)> {
    let body = serde_json::to_vec(body).map_err(failed)?;
    let ip = address.ip().to_string();
    let request = HttpClientRequest::new(&ip, address.port(), "POST", path)
        .content_type(Some("application/json"))
        .body(&body)
        .max_response_bytes(MAX_BODY);
    let response = http_request(&request).map_err(|err| (SetupFailure::Unreachable, err))?;
    let reason = match response.status {
        200 | 202 => return Ok((response.status, response.body)),
        409 if String::from_utf8_lossy(&response.body).contains("busy") => SetupFailure::Busy,
        409 => SetupFailure::Changed,
        410 => SetupFailure::Declined,
        _ => SetupFailure::Failed,
    };
    let detail = match response.status {
        500 => "the other computer shows why".to_string(),
        status => format!("HTTP {status}"),
    };
    Err((reason, anyhow::anyhow!(detail)))
}

fn ask<H: PairingHost>(
    host: &Arc<H>,
    id: &str,
    peer: &Peer,
    address: SocketAddr,
    plan: SetupPlan,
) -> Asked<()> {
    let pairing = host.pairing();
    let secret = PairingSecret::generate().map_err(failed)?;
    let ours = secret.reveal();
    let start = StartRequest { version: VERSION, plan, commitment: ours.commitment() };
    let theirs: Reveal =
        serde_json::from_slice(&post(address, "/setup/start", &start)?.1).map_err(failed)?;
    let reveal = Reveal { id: theirs.id.clone(), public: ours.public, salt: ours.salt };
    post(address, "/setup/reveal", &reveal)?;
    let channel = secret
        .finish(true, PairingReveal { public: theirs.public, salt: theirs.salt }, plan.as_str())
        .map_err(failed)?;
    let channel = Arc::new(channel);

    let mut coded = false;
    let mut asked = Instant::now();
    let send_existing = loop {
        {
            let mut inner = pairing.lock();
            let Some(session) = inner.session.as_mut().filter(|session| session.id == id) else {
                drop(inner);
                // Canceled or timed out here. Tell the other computer, so its request closes too.
                let _ = post(address, "/setup/cancel", &Finish { id: theirs.id, sealed: vec![] });
                return Ok(());
            };
            if !coded {
                session.step = Step::Coded(channel.clone());
                session.since = Instant::now();
                coded = true;
            }
            if session.confirmed {
                break session.send_existing;
            }
        }
        // Notice when the other person declines, without waiting for an approval here.
        if asked.elapsed() > Duration::from_secs(1) {
            asked = Instant::now();
            let ask = Finish { id: theirs.id.clone(), sealed: vec![] };
            if let Err((reason @ SetupFailure::Declined, err)) = post(address, "/setup/finish", &ask) {
                return Err((reason, err));
            }
        }
        thread::sleep(Duration::from_millis(150));
    };
    let send = |sealed: Vec<u8>| -> Asked<Option<Vec<u8>>> {
        let finish = Finish { id: theirs.id.clone(), sealed };
        let started = Instant::now();
        loop {
            if !pairing.lock().session.as_ref().is_some_and(|session| session.id == id) {
                let _ = post(address, "/setup/cancel", &finish);
                return Ok(None);
            }
            match post(address, "/setup/finish", &finish) {
                Ok((200, body)) => return Ok(Some(body)),
                // The answer may have been lost. The other computer repeats it.
                Ok(_) => thread::sleep(Duration::from_millis(500)),
                // Nobody can cancel the last step, so it has its own limit.
                Err((SetupFailure::Unreachable, _)) if started.elapsed() < REQUEST_TTL => {
                    thread::sleep(Duration::from_millis(500));
                }
                Err(err) => return Err(err),
            }
        }
    };
    // Create and send nothing until both people have approved.
    if send(vec![])?.is_none() {
        return Ok(());
    }

    // Both computers use the settings as they are now, even if somebody edits them meanwhile.
    let mut sync = host.sync_config();
    let stage = setup_stage(&sync);
    if !plan_fits(plan, stage, if plan == SetupPlan::Join { SetupStage::Member } else { SetupStage::New }) {
        return Err((SetupFailure::Changed, anyhow::anyhow!("sync settings changed")));
    }
    host.check().map_err(failed)?;
    let grant = if plan == SetupPlan::Join {
        None
    } else {
        let mut grant = if stage == SetupStage::Member {
            grant_from(host).map_err(failed)?
        } else {
            Grant {
                key: Some(host.shared_key().map_err(failed)?),
                hub: None,
                port: sync.port,
                auth_token: token().map_err(failed)?,
            }
        };
        if plan == SetupPlan::PeerRelay {
            grant.key = None;
        }
        Some(grant)
    };
    let sealed = channel
        .seal(&serde_json::to_vec(&grant).map_err(failed)?)
        .map_err(failed)?;
    // From here on the other computer may have changed its settings, so finish here as well.
    let still_open = match pairing.lock().session.as_mut().filter(|session| session.id == id) {
        Some(session) => {
            session.applying = true;
            true
        }
        None => false,
    };
    if !still_open {
        let _ = post(address, "/setup/cancel", &Finish { id: theirs.id, sealed: vec![] });
        return Ok(());
    }
    let Some(answer) = send(sealed)? else { return Ok(()) };
    let answer: Finish = serde_json::from_slice(&answer).map_err(failed)?;
    let granted: Option<Grant> = channel
        .open(&answer.sealed)
        .and_then(|plain| Ok(serde_json::from_slice(&plain)?))
        .map_err(failed)?;
    match (grant, granted) {
        (Some(grant), _) if plan == SetupPlan::PeerClient => {
            if stage == SetupStage::New {
                sync.enabled = true;
                sync.role = SyncRole::Hub;
                sync.relay_only = false;
                sync.bind = "tailscale".into();
                sync.auth_token = grant.auth_token;
                host.apply(sync, None, send_existing).map_err(failed)?;
            }
        }
        (Some(grant), _) => {
            sync.enabled = true;
            sync.role = SyncRole::Client;
            sync.relay_only = false;
            sync.hub = peer.address.clone();
            sync.auth_token = grant.auth_token;
            host.apply(sync, None, send_existing).map_err(failed)?;
        }
        (None, Some(grant)) => {
            receive(host, SetupPlan::PeerClient, peer, &grant, send_existing).map_err(failed)?;
        }
        (None, None) => return Err(failed(anyhow::anyhow!("the other computer sent no settings"))),
    }
    pairing.succeed(id, None);
    Ok(())
}

#[cfg(test)]
#[path = "pairing/tests.rs"]
mod tests;
