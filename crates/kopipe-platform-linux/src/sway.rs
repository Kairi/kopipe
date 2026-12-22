//! Read the focused window via Sway's i3-compatible GET_TREE request (sway-ipc(7)).
use anyhow::{Result, ensure};
use kopipe_core::WindowContext;
use serde::Deserialize;
use socket2::{Domain, SockAddr, Socket, Type};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, Instant};

const GET_TREE: u32 = 4;
const MAX_TREE_BYTES: usize = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_millis(250);
pub(super) const ADDRESS_PREFIX: &str = "sway:";

pub(super) fn active_window(path: &Path) -> Result<Option<WindowContext>> {
    // Container IDs are only unique within a compositor. The popup and daemon
    // may have inherited different sockets in nested sessions.
    let session = blake3::hash(path.as_os_str().as_bytes()).to_hex();
    get_tree(connect(path)?, &session[..16])
}

fn connect(path: &Path) -> Result<Socket> {
    // A blocking connect can stall on a full listen queue, before we can set
    // a timeout. On Linux a nonblocking Unix socket fails immediately instead.
    ensure!(path.is_absolute(), "invalid SWAYSOCK");
    let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    socket.set_nonblocking(true)?;
    socket.connect(&SockAddr::unix(path)?)?;
    socket.set_nonblocking(false)?;
    Ok(socket)
}

fn get_tree(mut stream: Socket, session: &str) -> Result<Option<WindowContext>> {
    let deadline = Instant::now() + TIMEOUT;
    let mut header = [0; 14];
    header[..6].copy_from_slice(b"i3-ipc");
    header[10..].copy_from_slice(&GET_TREE.to_ne_bytes());
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(&header)?;

    read_reply(TimedReader { stream, deadline }, session)
}

fn read_reply(mut reader: impl Read, session: &str) -> Result<Option<WindowContext>> {
    let mut header = [0; 14];
    reader.read_exact(&mut header)?;
    ensure!(
        &header[..6] == b"i3-ipc" && header[10..] == GET_TREE.to_ne_bytes(),
        "invalid Sway GET_TREE reply"
    );
    let len = u32::from_ne_bytes(header[6..10].try_into()?) as usize;
    ensure!(len <= MAX_TREE_BYTES, "Sway tree too large");
    let mut tree = vec![0; len];
    reader.read_exact(&mut tree)?;
    parse_tree(&tree, session)
}

// Share one deadline across the header and all chunks of the payload.
struct TimedReader {
    stream: Socket,
    deadline: Instant,
}

impl Read for TimedReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(remaining))?;
        self.stream.read(buf)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Node {
    #[serde(rename = "type")]
    kind: String,
    id: Option<u64>,
    focused: bool,
    app_id: Option<String>,
    name: Option<String>,
    window_properties: Option<WindowProperties>,
    nodes: Vec<Node>,
    floating_nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct WindowProperties {
    class: Option<String>,
}

impl Node {
    fn focused_window(self, session: &str) -> Option<WindowContext> {
        if self.focused && matches!(self.kind.as_str(), "con" | "floating_con") {
            let app_class = self
                .app_id
                .filter(|id| !id.trim().is_empty())
                .or_else(|| self.window_properties?.class)
                .filter(|class| !class.trim().is_empty())?;
            return Some(WindowContext {
                address: Some(format!("{ADDRESS_PREFIX}{session}:{}", self.id?)),
                app_class,
                title: self.name.unwrap_or_default(),
            });
        }
        self.nodes
            .into_iter()
            .chain(self.floating_nodes)
            .find_map(|child| child.focused_window(session))
    }
}

fn parse_tree(raw: &[u8], session: &str) -> Result<Option<WindowContext>> {
    // Serde diagnostics may include unexpected values such as window titles.
    let root: Node =
        serde_json::from_slice(raw).map_err(|_| anyhow::anyhow!("invalid Sway tree"))?;
    Ok(root.focused_window(session))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::{KopipeConfig, PasteStrategy};

    const TREE: &[u8] = br#"{
        "type": "root", "nodes": [
            {"type": "output", "nodes": [
                {"type": "workspace", "nodes": [
                    {"type": "con", "id": 4, "app_id": "firefox", "focused": false},
                    {"type": "con", "nodes": [
                        {"type": "con", "id": 7, "app_id": "foot", "focused": true,
                         "name": "Terminal", "window_properties": {"class": "unused"}}
                    ]}
                ]}
            ]}
        ]
    }"#;

    #[test]
    fn focused_terminal_uses_the_configured_shortcut() {
        let window = parse_tree(TREE, "session").unwrap().unwrap();
        assert_eq!(window.address.as_deref(), Some("sway:session:7"));
        assert_eq!(window.title, "Terminal");
        assert_eq!(window.app_class, "foot");
        assert_eq!(
            KopipeConfig::default().effective_paste_strategy(Some(&window.app_class)),
            PasteStrategy::CtrlShiftV
        );
    }

    #[test]
    fn floating_xwayland_app_uses_class_for_privacy_checks() {
        let tree = br#"{"nodes": [], "floating_nodes": [
            {"type": "floating_con", "id": 9, "focused": true, "app_id": null,
             "name": null, "window_properties": {"class": "KeePassXC"}}
        ]}"#;
        let window = parse_tree(tree, "session").unwrap().unwrap();
        assert!(KopipeConfig::default().is_app_excluded(&window.app_class));
        assert!(window.title.is_empty());
    }

    #[test]
    fn never_guesses_focus_or_identity() {
        for tree in [
            r#"{"type":"workspace","focused":true,"id":4,"name":"Desktop"}"#,
            r#"{"type":"con","focused":false,"id":7,"app_id":"foot"}"#,
            r#"{"type":"con","focused":true,"app_id":"foot"}"#,
            r#"{"type":"con","focused":true,"id":7,"app_id":null}"#,
        ] {
            assert_eq!(parse_tree(tree.as_bytes(), "session").unwrap(), None);
        }
    }

    fn frame(magic: &[u8; 6], len: u32, kind: u32, body: &[u8]) -> Vec<u8> {
        [
            magic.as_slice(),
            &len.to_ne_bytes(),
            &kind.to_ne_bytes(),
            body,
        ]
        .concat()
    }

    #[test]
    fn reads_only_the_framed_reply() {
        let mut data = frame(b"i3-ipc", TREE.len() as u32, 4, TREE);
        data.extend_from_slice(b"extra");
        let mut input = data.as_slice();
        let window = read_reply(&mut input, "session").unwrap().unwrap();
        assert_eq!(window.app_class, "foot");
        assert_eq!(input, b"extra");
    }

    #[test]
    fn rejects_incorrect_truncated_or_oversized_frames() {
        for data in [
            frame(b"bogus!", 2, 4, b"{}"),
            frame(b"i3-ipc", 2, 1, b"{}"),
            frame(b"i3-ipc", 2, 4, b"{"),
            frame(b"i3-ipc", u32::MAX, 4, b"{}"),
        ] {
            assert!(read_reply(&data[..], "session").is_err());
        }
    }

    #[test]
    fn parse_errors_do_not_include_private_window_data() {
        let result = parse_tree(br#"{"id":"private"}"#, "session");
        assert!(!format!("{:#}", result.unwrap_err()).contains("private"));
    }
}
