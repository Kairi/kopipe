use super::*;
use kopipe_core::VaultKeyStorage::File;
use kopipe_store::sync_crypto::{ensure_sync_key, import_sync_key, sync_key_status};
use std::path::PathBuf;

struct Machine {
    pairing: Pairing,
    sync: Mutex<SyncConfig>,
    key_path: PathBuf,
    sent_existing: AtomicBool,
    _dir: tempfile::TempDir,
}

impl Machine {
    /// Both test computers see each other as a tailnet peer on 127.0.0.1.
    fn new(peer: &str) -> Result<(Arc<Self>, SocketAddr)> {
        let dir = tempfile::tempdir()?;
        let machine = Arc::new(Self {
            pairing: Pairing::default(),
            sync: Mutex::default(),
            key_path: dir.path().join("sync.key"),
            sent_existing: AtomicBool::new(false),
            _dir: dir,
        });
        machine.pairing.lock().tailscale = Some(TailscaleStatus {
            available: true,
            online: true,
            backend_state: "Running".into(),
            self_node: None,
            peers: vec![TailscalePeer {
                host_name: peer.into(),
                dns_name: format!("{peer}.tail1234.ts.net."),
                tailscale_ips: vec!["127.0.0.1".into()],
                os: "linux".into(),
                online: true,
                active: true,
                is_self: false,
            }],
        });
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let weak = Arc::downgrade(&machine);
        thread::spawn(move || {
            while let Some(machine) = weak.upgrade() {
                accept_one(&machine, &listener);
            }
        });
        Ok((machine, address))
    }

    fn key(&self) -> Option<String> {
        sync_key_status(File, &self.key_path).fingerprint
    }

    fn code(&self) -> String {
        for _ in 0..200 {
            match self.pairing.view().request {
                Some(request) if !request.code.is_empty() => return request.code,
                _ => thread::sleep(Duration::from_millis(20)),
            }
        }
        panic!("no code: {:?}", self.pairing.view().outcome);
    }

    fn outcome(&self) -> SetupOutcome {
        for _ in 0..400 {
            if let Some(outcome) = self.pairing.view().outcome {
                return outcome;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("still open: {:?}", self.pairing.view().request);
    }
}

impl PairingHost for Machine {
    fn pairing(&self) -> &Pairing {
        &self.pairing
    }
    fn sync_config(&self) -> SyncConfig {
        self.sync.lock().unwrap().clone()
    }
    fn has_sync_key(&self) -> bool {
        self.key().is_some()
    }
    fn shared_key(&self) -> Result<String> {
        Ok(ensure_sync_key(File, &self.key_path, false)?.0)
    }
    fn check(&self) -> Result<()> {
        Ok(())
    }
    fn apply(&self, sync: SyncConfig, key: Option<&str>, send_existing: bool) -> Result<()> {
        if let Some(key) = key {
            import_sync_key(File, &self.key_path, key)?;
        }
        self.sent_existing.store(send_existing, Ordering::Release);
        *self.sync.lock().unwrap() = sync;
        Ok(())
    }
}

/// `a` ("laptop") asks `b` ("desktop"), and people approve on both.
fn connect(a: &Arc<Machine>, b: &Arc<Machine>, to: SocketAddr, plan: SetupPlan) -> Result<()> {
    let peer = Peer { name: "desktop".into(), address: "desktop.tail1234.ts.net".into() };
    a.pairing.dismiss();
    b.pairing.dismiss();
    invite_at(a, peer, to, plan)?;
    let code = a.code();
    assert_eq!(code, b.code());
    // One approval changes nothing on either computer.
    a.pairing.confirm(&code, true)?;
    thread::sleep(Duration::from_millis(300));
    assert!(b.pairing.view().request.is_some_and(|request| request.incoming && !request.confirmed));
    assert!(a.pairing.view().outcome.is_none());
    b.pairing.confirm(&code, false)?;
    assert_eq!(a.outcome(), SetupOutcome::Connected { peer: "desktop".into() });
    assert_eq!(b.outcome(), SetupOutcome::Connected { peer: "laptop".into() });
    Ok(())
}

#[test]
fn each_role_ends_in_a_matching_setup() -> Result<()> {
    for plan in [SetupPlan::PeerHub, SetupPlan::PeerRelay, SetupPlan::PeerClient] {
        let (a, _) = Machine::new("desktop")?;
        let (b, to) = Machine::new("laptop")?;
        connect(&a, &b, to, plan)?;
        let (ours, theirs) = (a.sync_config(), b.sync_config());
        assert!(ours.enabled && theirs.enabled);
        assert_eq!(ours.auth_token, theirs.auth_token);
        assert_eq!(ours.auth_token.len(), 64);
        assert!(a.key().is_some() && a.sent_existing.load(Ordering::Acquire));
        assert!(!b.sent_existing.load(Ordering::Acquire));
        if plan == SetupPlan::PeerClient {
            assert_eq!((ours.role, theirs.role), (SyncRole::Hub, SyncRole::Client));
            assert_eq!(theirs.hub, "laptop.tail1234.ts.net");
        } else {
            assert_eq!((ours.role, theirs.role), (SyncRole::Client, SyncRole::Hub));
            assert_eq!(ours.hub, "desktop.tail1234.ts.net");
        }
        // A relay never receives the key.
        assert_eq!(theirs.relay_only, plan == SetupPlan::PeerRelay);
        assert_eq!(b.key(), a.key().filter(|_| plan != SetupPlan::PeerRelay));
    }
    Ok(())
}

#[test]
fn a_third_computer_can_be_added_or_can_join() -> Result<()> {
    for plan in [SetupPlan::PeerClient, SetupPlan::Join] {
        let (member, to_member) = Machine::new("laptop")?;
        let (fresh, to_fresh) = Machine::new("laptop")?;
        *member.sync.lock().unwrap() = SyncConfig {
            enabled: true,
            hub: "relay.tail1234.ts.net".into(),
            port: 7999,
            auth_token: "shared".into(),
            ..Default::default()
        };
        let before = member.sync_config();
        member.shared_key()?;
        if plan == SetupPlan::Join {
            connect(&fresh, &member, to_member, plan)?;
        } else {
            connect(&member, &fresh, to_fresh, plan)?;
        }
        assert_eq!(member.sync_config(), before);
        assert_eq!(fresh.key(), member.key());
        let sync = fresh.sync_config();
        assert_eq!((sync.hub, sync.port, sync.auth_token), (before.hub, before.port, before.auth_token));
    }
    Ok(())
}

#[test]
fn declining_changes_nothing_and_closes_both_requests() -> Result<()> {
    let peer = Peer { name: "desktop".into(), address: "desktop".into() };
    for decline_here in [true, false] {
        let (a, _) = Machine::new("desktop")?;
        let (b, to) = Machine::new("laptop")?;
        invite_at(&a, peer.clone(), to, SetupPlan::PeerHub)?;
        assert_eq!(a.code(), b.code());
        assert!(a.pairing.confirm("wrong", true).is_err());
        // A second request cannot replace the one on screen.
        assert!(matches!(
            post(to, "/setup/start", &StartRequest {
                version: VERSION,
                plan: SetupPlan::PeerHub,
                commitment: [0; 32],
            }),
            Err((SetupFailure::Busy, _))
        ));
        let other = if decline_here {
            a.pairing.cancel();
            &b
        } else {
            // Nobody has pressed anything here yet.
            b.pairing.cancel();
            &a
        };
        assert!(matches!(
            other.outcome(),
            SetupOutcome::Failed { reason: SetupFailure::Declined, .. }
        ));
        for machine in [&a, &b] {
            assert_eq!(machine.sync_config(), SyncConfig::default());
            assert!(machine.key().is_none());
        }
    }
    Ok(())
}

#[test]
fn the_other_side_cannot_skip_the_commitment_or_the_approval() -> Result<()> {
    let (b, to) = Machine::new("laptop")?;
    let secret = PairingSecret::generate().unwrap();
    let ours = secret.reveal();
    let start = |commitment| StartRequest { version: VERSION, plan: SetupPlan::PeerHub, commitment };
    let begin = |commitment| -> Reveal {
        serde_json::from_slice(&post(to, "/setup/start", &start(commitment)).unwrap().1).unwrap()
    };
    // Another key than the committed one ends the request before anybody sees a code.
    let theirs = begin([7; 32]);
    let reveal = |id: &str| Reveal { id: id.into(), public: ours.public, salt: ours.salt };
    assert!(post(to, "/setup/reveal", &reveal(&theirs.id)).is_err());
    assert!(b.pairing.view().request.is_none());

    let theirs = begin(ours.commitment());
    post(to, "/setup/reveal", &reveal(&theirs.id)).unwrap();
    let channel = secret
        .finish(true, PairingReveal { public: theirs.public, salt: theirs.salt }, "peer_hub")?;
    let grant = Grant { key: Some("bad".into()), hub: None, port: 7384, auth_token: String::new() };
    let sealed = channel.seal(&serde_json::to_vec(&Some(grant))?)?;
    let finish = Finish { id: theirs.id, sealed };
    assert_eq!(post(to, "/setup/finish", &finish).unwrap().0, 202);
    assert_eq!(b.sync_config(), SyncConfig::default());
    // An approved request with a broken key fails without changing the settings.
    b.pairing.confirm(channel.code(), true)?;
    assert!(post(to, "/setup/finish", &finish).is_err());
    assert_eq!(b.sync_config(), SyncConfig::default());
    assert!(matches!(b.outcome(), SetupOutcome::Failed { reason: SetupFailure::Failed, .. }));
    Ok(())
}

#[test]
fn a_computer_outside_the_tailnet_and_a_web_page_get_no_answer() -> Result<()> {
    let (b, to) = Machine::new("laptop")?;
    let get = || {
        let request = HttpClientRequest::new("127.0.0.1", to.port(), "GET", "/setup");
        http_request(&request).map(|response| response.status)
    };
    assert_eq!(get()?, 200);
    use std::io::{Read, Write};
    let mut page = TcpStream::connect(to)?;
    page.write_all(b"GET /setup HTTP/1.1\r\nHost: x\r\nOrigin: https://example.com\r\n\r\n")?;
    let mut answer = String::new();
    page.read_to_string(&mut answer)?;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    b.pairing.lock().tailscale.as_mut().unwrap().peers.clear();
    assert!(get().is_err());
    Ok(())
}
