use super::*;
use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, SystemTime};

// A one-shot editor can reopen a different UI process. Share the recovery
// path only, never the contents of an edit rejected by the privacy policy.
fn notice_path() -> PathBuf {
    kopipe_core::default_data_dir().join("unsaved-edit")
}

pub(super) fn take_recovery_notice() -> Option<String> {
    let path = notice_path();
    let notice = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(path);
    Some(notice)
}

enum Target {
    Clip(Ulid, String),
    New(&'static str),
}

struct Edit {
    target: Target,
    saved: String,
}

impl Edit {
    fn import(&mut self, path: &Path) -> bool {
        let Ok(text) = fs::read_to_string(path) else { return false };
        if text == self.saved {
            return true;
        }
        let result = match &self.target {
            Target::Clip(id, hash) => backend::update_history_text(*id, text, hash).map(|item| (item, true)),
            Target::New(source) => backend::add_history_text(text, source),
        };
        let Ok((item, owned)) = result else { return false };
        if owned {
            self.target = Target::Clip(item.id, item.content_hash);
        }
        self.saved = item.text_content.unwrap_or_default();
        true
    }

    fn run(&mut self, path: &Path, mut process: Child, initial: Option<(SystemTime, u64)>) -> bool {
        // Editors may replace the file on save and stay open for a long time.
        // Wait for a stable write, then always read once more on successful exit.
        let mut checked = initial;
        let mut previous = initial;
        loop {
            match process.try_wait() {
                Ok(Some(status)) => return status.success() && self.import(path),
                Err(_) => return false,
                Ok(None) => {}
            }
            thread::sleep(Duration::from_millis(150));
            let current = file_stamp(path);
            if current.is_some() && current == previous && current != checked {
                self.import(path);
                checked = current;
            }
            previous = current;
        }
    }
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let info = fs::metadata(path).ok()?;
    Some((info.modified().ok()?, info.len()))
}

fn needs_terminal(name: &str, editor: &Command) -> bool {
    match name {
        "nvim" | "vim" | "vi" | "nano" | "hx" | "helix" | "micro" => true,
        "emacs" | "emacsclient" => editor
            .get_args()
            .any(|a| matches!(a.to_str(), Some("-t" | "-nw" | "--tty" | "--no-window-system"))),
        _ => false,
    }
}

fn spawn_editor(path: &Path) -> anyhow::Result<Child> {
    let default = if cfg!(windows) { "notepad" } else { "nvim" };
    let editor = kopipe_core::editor_command(default)?;
    let name = Path::new(editor.get_program())
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut cmd = Command::new(editor.get_program());
    cmd.args(
        editor
            .get_args()
            .filter(|arg| name != "emacsclient" || !matches!(arg.to_str(), Some("-n" | "--no-wait"))),
    );
    if needs_terminal(&name, &editor) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            cmd.creation_flags(CREATE_NEW_CONSOLE);
        }
        #[cfg(not(windows))]
        {
            // A launcher which hands off to an existing terminal exits too early.
            let known_terminals: [(&str, &[&str]); 9] = [
                ("foot", &["-e"]),
                ("ghostty", &["--gtk-single-instance=false", "-e"]),
                ("alacritty", &["-e"]),
                ("kitty", &["-e"]),
                ("wezterm", &["start", "--always-new-process", "--"]),
                ("gnome-terminal", &["--wait", "--"]),
                ("konsole", &["--nofork", "-e"]),
                ("xfce4-terminal", &["--disable-server", "-x"]),
                ("xterm", &["-e"]),
            ];
            if let Ok(env_term) = std::env::var("TERMINAL") {
                let term = env_term.trim();
                if !term.is_empty() {
                    let base = Path::new(term)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(term);
                    let flags = known_terminals
                        .iter()
                        .find_map(|&(name, flags)| (name == base).then_some(flags))
                        .unwrap_or(&["-e"]);
                    if let Ok(child) = Command::new(term)
                        .args(flags)
                        .arg(cmd.get_program())
                        .args(cmd.get_args())
                        .arg(path)
                        .spawn()
                    {
                        return Ok(child);
                    }
                }
            }
            for (term, flags) in known_terminals {
                if let Ok(child) = Command::new(term)
                    .args(flags)
                    .arg(cmd.get_program())
                    .args(cmd.get_args())
                    .arg(path)
                    .spawn()
                {
                    return Ok(child);
                }
            }
            anyhow::bail!("no terminal available for {name}");
        }
    }
    if matches!(name.as_str(), "code" | "code-insiders" | "codium" | "cursor" | "zed" | "subl")
        && !cmd.get_args().any(|a| a == "--wait" || a == "-w")
    {
        cmd.arg("--wait");
    }
    Ok(cmd.arg(path).spawn()?)
}

impl KopipeWindow {
    pub(super) fn external_editor_button(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.l10n();
        let label = if compact {
            t.pick("Editor", "エディター", "编辑器", "편집기")
        } else {
            t.pick("External Editor", "外部エディター", "外部编辑器", "외부 편집기")
        };
        chrome::button(
            "edit-ext-editor",
            icons::FILE_EDIT,
            label,
            (!compact).then_some("Ctrl+Shift+E"),
            chrome::ButtonTone::Secondary,
            &self.palette,
        )
        .text_xs()
        .tooltip(make_tooltip(t.cmd_external_editor()))
        .on_click(cx.listener(|this, _, window, cx| this.open_in_external_editor(window, cx)))
        .test_support()
        .into_any_element()
    }

    pub(super) fn open_in_external_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.onboarding.is_some() {
            return;
        }
        let (mut edit, text, tab) = match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor } => (
                match &self.app.draft {
                    Some(Draft { kind: DraftKind::Clip { id, saved_hash }, initial }) => {
                        Edit { target: Target::Clip(*id, saved_hash.clone()), saved: initial.concat() }
                    }
                    _ => return,
                },
                editor.read(cx).value().to_string(),
                self.app.category,
            ),
            RightPaneMode::NewHistoryForm { body_input, .. } => (
                Edit { target: Target::New(self.app.new_text_source()), saved: String::new() },
                body_input.read(cx).value().to_string(),
                if self.app.category == CategoryTab::Prompts { CategoryTab::Prompts } else { CategoryTab::Later },
            ),
            RightPaneMode::Preview if self.app.category.is_active_history() => {
                let visible = self.app.visible_history();
                let Some(item) = visible.get(self.app.selected_idx) else { return };
                let Some(text) = item.text_content.as_ref().filter(|_| item.kind != ContentKind::Image)
                else {
                    return;
                };
                (
                    Edit { target: Target::Clip(item.id, item.content_hash.clone()), saved: text.clone() },
                    text.clone(),
                    self.app.category,
                )
            }
            _ => return,
        };
        let t = self.l10n();
        let start = || -> anyhow::Result<_> {
            let mut builder = tempfile::Builder::new();
            builder.prefix("kopipe-edit-");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(fs::Permissions::from_mode(0o700));
            }
            let dir = builder.tempdir()?;
            let ext = kopipe_core::infer_text_extension(&text);
            let path = dir.path().join(format!("clip.{ext}"));
            fs::write(&path, &text)?;
            let stamp = file_stamp(&path);
            let process = spawn_editor(&path)?;
            Ok((dir, path, stamp, process))
        };
        let (dir, path, stamp, process) = match start() {
            Ok(launched) => launched,
            Err(err) => {
                let label = t.pick(
                    "Cannot open editor",
                    "エディターを開けません",
                    "无法打开编辑器",
                    "편집기를 열 수 없습니다",
                );
                return self.show_toast(format!("{label} · {err}"), cx);
            }
        };
        let return_tab = tab.as_str().to_string();
        let editing = thread::spawn(move || {
            if !edit.run(&path, process, stamp) {
                let _ = dir.keep();
                let label = t.pick(
                    "Edit not saved. Your text is in",
                    "編集を保存できませんでした。内容の保存先",
                    "编辑未保存。内容保留在",
                    "편집을 저장하지 못했습니다. 내용 위치",
                );
                let message = format!("{label} {}", path.display());
                eprintln!("kopipe: {message}");
                if let Err(error) = fs::write(notice_path(), message) {
                    eprintln!("kopipe: could not save recovery notice: {error}");
                }
            }
            // Reopen kopipe on the original tab after the external editor closes.
            let ui_sock = default_ui_socket_path();
            if !matches!(
                send_ui_command(&ui_sock, &UiCommand::Open { tab: return_tab.clone() },),
                Ok(UiResponse::Ok)
            ) && let Ok(exe) = std::env::current_exe()
            {
                let _ = std::process::Command::new(exe).args(["ui", "--tab", &return_tab]).spawn();
            }
        });

        if self.resident {
            return self.close_popup(window, cx);
        }
        // A one-shot process must outlive its window to save the edit.
        cx.set_quit_mode(QuitMode::Explicit);
        window.remove_window();
        cx.spawn(async move |_, cx| {
            cx.background_executor().spawn(async move { editing.join() }).await.ok();
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, Target, fs};
    use crate::ui_tests::TempKopipeEnv;
    use kopipe_store::Store;

    #[test]
    fn editor_arguments_keep_quoted_words_and_empty_fallbacks() {
        let _env = TempKopipeEnv::new("editor-argv");
        // SAFETY: TempKopipeEnv serializes and restores VISUAL.
        unsafe { std::env::set_var("VISUAL", "emacsclient -t -a '' -s 'test socket'") };
        let editor = kopipe_core::editor_command("nvim").unwrap();
        assert!(super::needs_terminal("emacsclient", &editor));
        assert_eq!(editor.get_args().collect::<Vec<_>>(), ["-t", "-a", "", "-s", "test socket"]);
        unsafe { std::env::set_var("VISUAL", "editor 'unfinished") };
        assert!(kopipe_core::editor_command("nvim").is_err());
    }

    #[test]
    fn an_external_draft_cannot_take_ownership_of_an_identical_note() {
        let _env = TempKopipeEnv::new("external-duplicate");
        let store = Store::open_default().unwrap();
        let original = store.record_manual_text("kopipe-ui", "Meeting details".to_string()).unwrap().0;
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut edit = Edit { target: Target::New("kopipe-ui"), saved: String::new() };
        for line in ["Meeting details", "Meeting details for Monday", "Meeting details for Tuesday"] {
            fs::write(file.path(), line).unwrap();
            assert!(edit.import(file.path()));
        }
        let first = store.get_history_item(original.id).unwrap().unwrap();
        assert_eq!(first.text_content, original.text_content);
        let second = store.popup_history(5).unwrap().into_iter().find(|row| row.id != first.id).unwrap();
        assert!(second.paste_later);
        assert_eq!(second.text_content.as_deref(), Some("Meeting details for Tuesday"));
        assert_eq!(store.history_count().unwrap(), 2);
    }

    #[test]
    fn reimport_never_overwrites_a_concurrent_save_or_a_deleted_clip() {
        let _env = TempKopipeEnv::new("external-race");
        let store = Store::open_default().unwrap();
        let item = store.record_manual_text("kopipe-ui", "Original".to_string()).unwrap().0;
        let mut edit =
            Edit { target: Target::Clip(item.id, item.content_hash.clone()), saved: "Original".into() };
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), "External version").unwrap();
        store.update_history_text(item.id, "Another window".into()).unwrap();
        assert!(!edit.import(file.path()));
        assert!(
            store
                .update_history_text_if_current(item.id, "Old version".into(), Some(&item.content_hash))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store.get_history_item(item.id).unwrap().unwrap().text_content.as_deref(),
            Some("Another window")
        );
        store.soft_delete(item.id).unwrap();
        assert!(!edit.import(file.path()));
        assert_eq!(store.history_count().unwrap(), 0);
    }
}
