use kopipe_store::Store;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use ulid::Ulid;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(Ulid::new().to_string());
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn add(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kopipe"))
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("APPDATA", &self.0)
            .env("LOCALAPPDATA", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0)
            .args(["secret", "add", "--label", "example"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        for stream in [&output.stdout, &output.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains("synthetic-value"));
        }
        output
    }

    fn store(&self) -> Store {
        Store::open_in_dir(self.0.join("kopipe")).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn stdin_saves_multiline_text_without_exposing_the_value() {
    let home = Sandbox::new();
    let output = home.add(
        &["--stdin", "--json"],
        "  synthetic-value\n鍵  \n\r\n".as_bytes(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let saved: kopipe_core::SecretSummary = serde_json::from_slice(&output.stdout).unwrap();
    let item = home.store().get_secret_item(saved.id).unwrap().unwrap();
    assert_eq!(item.secret_value, "  synthetic-value\n鍵  \n");
}

#[test]
fn exactly_one_valid_input_is_required() {
    let home = Sandbox::new();
    let cases: &[(&[&str], &[u8])] = &[
        (&[], b""),
        (&["--value", ""], b""),
        (&["--stdin", "--value", "synthetic-value"], b""),
        (&["--stdin"], b""),
        (&["--stdin"], b"\n"),
        (&["--stdin"], b"\r\n"),
        (&["--stdin"], b"synthetic-value\xff"),
        (&["--stdin"], b"synthetic-value\0"),
    ];
    for (args, input) in cases {
        let output = home.add(args, input);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    assert!(home.store().list_secrets("").unwrap().is_empty());
}

#[test]
fn size_limit_covers_raw_input_and_json_escaping() {
    let home = Sandbox::new();
    let limit = kopipe_ipc::MAX_IPC_LINE_BYTES as usize;
    for (byte, len) in [(b'a', limit + 1), (b'"', limit / 2)] {
        let output = home.add(&["--stdin"], &vec![byte; len]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("size limit"));
    }
    assert!(home.store().list_secrets("").unwrap().is_empty());
}

#[test]
fn explicit_value_is_still_supported_verbatim() {
    let home = Sandbox::new();
    let output = home.add(&["--value", "synthetic-value\n"], b"");
    assert!(output.status.success());
    let store = home.store();
    let saved = store.list_secrets("").unwrap();
    assert_eq!(saved.len(), 1);
    let item = store.get_secret_item(saved[0].id).unwrap().unwrap();
    assert_eq!(item.secret_value, "synthetic-value\n");
}

#[test]
fn daemon_rejection_and_lost_reply_do_not_trigger_local_writes() {
    use kopipe_ipc::{IpcRequest, IpcResponse, bind_listener, handle_connection};

    let home = Sandbox::new();
    #[cfg(unix)]
    let socket = home.0.join("kopipe.sock");
    #[cfg(windows)]
    let socket = home.0.join("kopipe/run/kopipe.sock");
    let listener = bind_listener(&socket).unwrap();
    let server = std::thread::spawn(move || {
        handle_connection(listener.accept().unwrap(), |request| {
            let IpcRequest::AddSecret { value, .. } = request else {
                panic!()
            };
            assert_eq!(value, "synthetic-value");
            IpcResponse::Error { message: value }
        })
        .unwrap();
        drop(listener.accept().unwrap());
    });
    for expected in ["daemon rejected", "unconfirmed"] {
        let output = home.add(&["--stdin"], b"synthetic-value\n");
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
    }
    server.join().unwrap();
    assert!(home.store().list_secrets("").unwrap().is_empty());
}
