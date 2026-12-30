//! Keeps tests away from the user's data and settings.

use kopipe_core::{ContentKind, HistoryItem, NewHistoryEntry, WindowContext, classify_text};
use kopipe_store::Store;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use ulid::Ulid;

static ENV_LOCK: Mutex<()> = Mutex::new(());

pub struct TempKopipeEnv {
    _guard: MutexGuard<'static, ()>,
    pub root: PathBuf,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl TempKopipeEnv {
    pub fn new(name: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // macOS temp paths leave little space for a Unix socket. A descriptive
        // test name can make connect() fail before the local clipboard is tried.
        let root = std::env::temp_dir().join(format!("k-{}", Ulid::new()));
        std::fs::create_dir(&root).unwrap_or_else(|err| panic!("create test directory for {name}: {err}"));
        let data_home = root.join("data");
        let config_home = root.join("config");
        let runtime_dir = root.join("r");
        std::fs::create_dir_all(&data_home).expect("create temp data dir");
        std::fs::create_dir_all(&config_home).expect("create temp config dir");
        std::fs::create_dir_all(&runtime_dir).expect("create temp runtime dir");

        let paths = [
            ("XDG_DATA_HOME", &data_home),
            ("XDG_CONFIG_HOME", &config_home),
            ("XDG_CACHE_HOME", &root.join("cache")),
            ("XDG_RUNTIME_DIR", &runtime_dir),
            ("HOME", &root),
            ("USERPROFILE", &root),
            ("APPDATA", &data_home),
            ("LOCALAPPDATA", &data_home),
            ("XDG_STATE_HOME", &data_home),
            ("ZDOTDIR", &root),
            ("HISTFILE", &root.join(".bash_history")),
            ("VISUAL", &root.join("no-editor")),
            // Tests must never reload the shortcuts of the desktop they run on.
            ("HYPRLAND_INSTANCE_SIGNATURE", &PathBuf::new()),
        ];
        let previous = paths
            .into_iter()
            .map(|(key, path)| {
                let old = std::env::var_os(key);
                // SAFETY: Serialized by ENV_LOCK across tests in this binary.
                unsafe { std::env::set_var(key, path) };
                (key, old)
            })
            .collect();
        Self { _guard: guard, root, previous }
    }

    /// Standalone previews can leave GPUI threads running until process exit.
    pub fn for_process(name: &str) -> Self {
        let mut env = Self::new(name);
        // Never mutate the environment during multithreaded shutdown.
        env.previous.clear();
        env
    }

    pub fn seed_sample_store(&self) {
        let store = Store::open_default().expect("open temp store");
        let samples = [
            (
                "日本語のクリップボード検索テスト",
                "ghostty",
                "terminal",
            ),
            (
                "https://github.com/Kairi/kopipe",
                "firefox",
                "GitHub",
            ),
            ("#89B4FA", "hyprpicker", "Color Picker"),
            (
                "fn main() {\n    println!(\"hello kopipe\");\n}",
                "zed",
                "main.rs",
            ),
            (
                "Review the Windows CI workflow and verify UI rendering",
                "claude-code",
                "Prompt",
            ),
        ];

        for (text, app, title) in samples {
            let kind = classify_text(text);
            let content_hash = format!("test-hash-{text}");
            store
                .record_history(NewHistoryEntry {
                    source: Some(WindowContext {
                        address: None,
                        app_class: app.to_string(),
                        title: title.to_string(),
                    }),
                    kind,
                    mime_types: vec!["text/plain;charset=utf-8".to_string()],
                    text_content: Some(text.to_string()),
                    html_content: None,
                    blob_bytes: None,
                    image_width: None,
                    image_height: None,
                    content_hash,
                    byte_size: text.len() as u64,
                })
                .expect("record sample item");
        }

        store
            .upsert_snippet(
                None,
                Some("Work"),
                "Greeting".to_string(),
                "Hello {{name}}, welcome to Kopipe!".to_string(),
                Some("greet".to_string()),
            )
            .expect("insert sample snippet");

        store
            .record_secret(
                "OpenAI Test Key".to_string(),
                "openai".to_string(),
                "sk-test-1234567890abcdef1234567890".to_string(),
                Some("ghostty".to_string()),
                24,
            )
            .expect("insert sample secret");
    }
}

impl Drop for TempKopipeEnv {
    fn drop(&mut self) {
        // SAFETY: Serialized by ENV_LOCK across tests in this binary.
        unsafe {
            for (key, old) in &self.previous {
                match old {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn sample_history_item(text: &str, kind: ContentKind) -> HistoryItem {
    let now = kopipe_store::now_ms();
    HistoryItem {
        id: Ulid::new(),
        paste_later: false,
        host_id: "test-host".to_string(),
        hostname: "test-machine".to_string(),
        source_app: Some("ghostty".to_string()),
        source_title: Some("shell".to_string()),
        kind,
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        text_content: Some(text.to_string()),
        html_content: None,
        blob_hash: None,
        byte_size: text.len() as u64,
        image_width: None,
        image_height: None,
        content_hash: format!("hash-{text}"),
        pinned: false,
        use_count: 0,
        created_at_ms: now,
        last_used_at_ms: now,
        updated_at_ms: now,
        deleted_at_ms: None,
        link: None,
    }
}
