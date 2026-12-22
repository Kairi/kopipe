use super::*;
use crate::ui_tests::TempKopipeEnv;

#[cfg(unix)]
#[test]
fn lost_reply_does_not_undo_a_successful_pin() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    let _env = TempKopipeEnv::new("pin");
    let id = add_history_text("sample".into(), "kopipe-ui").unwrap().id;
    let listener = UnixListener::bind(default_socket_path()).unwrap();
    let daemon = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.contains(&id.to_string()));
        assert_eq!(
            Store::open_default().unwrap().toggle_pin(id).unwrap(),
            Some(true)
        );
        // Closing the stream here loses the reply after the daemon has committed.
    });
    let result = toggle_pin(id);
    daemon.join().unwrap();
    let item = Store::open_default()
        .unwrap()
        .get_history_item(id)
        .unwrap()
        .unwrap();
    assert_eq!((item.pinned, result), (true, None));
}

#[test]
fn rejected_snippet_does_not_get_saved_locally() {
    let _env = TempKopipeEnv::new("add");
    let listener = kopipe_ipc::bind_listener(&default_socket_path()).unwrap();
    let daemon = std::thread::spawn(move || {
        kopipe_ipc::handle_connection(listener.accept().unwrap(), |_| IpcResponse::Error {
            message: "rejected".into(),
        })
        .unwrap();
    });
    let result = upsert_snippet(None, "Title".into(), "Body".into());
    daemon.join().unwrap();
    let saved = Store::open_default().unwrap().list_snippets("").unwrap();
    assert_eq!((saved.snippets.len(), result.is_some()), (0, false));
}

#[test]
fn daemon_deletions_require_confirmation() {
    let _env = TempKopipeEnv::new("del");
    let secret = add_secret("Label".into(), "sample".into()).unwrap();
    let snippet = upsert_snippet(None, "Title".into(), "Body".into()).unwrap();
    let listener = kopipe_ipc::bind_listener(&default_socket_path()).unwrap();
    let daemon = std::thread::spawn(move || {
        for reply in [
            IpcResponse::Deleted { deleted: false },
            IpcResponse::Error {
                message: "rejected".into(),
            },
            IpcResponse::Ok,
            IpcResponse::Deleted { deleted: true },
        ] {
            kopipe_ipc::handle_connection(listener.accept().unwrap(), |_| reply).unwrap();
        }
    });
    assert!(!delete_secret(secret.id));
    assert!(!delete_snippet(snippet.id));
    assert!(!delete_secret(secret.id));
    assert!(delete_snippet(snippet.id));
    daemon.join().unwrap();
    let store = Store::open_default().unwrap();
    assert_eq!(store.list_snippets("").unwrap().snippets.len(), 1);
    assert_eq!(store.list_secrets("").unwrap().len(), 1);
}

#[test]
fn offline_mutations_report_store_results() {
    let _env = TempKopipeEnv::new("off");
    let secret = add_secret("Label".into(), "sample".into()).unwrap();
    let snippet = upsert_snippet(None, "Title".into(), "Body".into()).unwrap();
    assert_eq!(toggle_secret_pin(secret.id), Some(true));
    assert!(delete_secret(secret.id));
    assert!(!delete_secret(secret.id));
    assert!(delete_snippet(snippet.id));
    assert!(!delete_snippet(snippet.id));
}
