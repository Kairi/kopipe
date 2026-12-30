//! A marked block in a file that belongs to the user, with a backup until the change is known to work.

use anyhow::{Context, Result, bail};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub(crate) const COMPOSITOR_CMD_TIMEOUT: Duration = Duration::from_secs(4);

/// Runs a compositor helper subprocess with a hard timeout so a stalled IPC socket never hangs UI or setup.
pub(crate) fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            bail!("command timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub(crate) struct FileBackup {
    target: PathBuf,
    backup_path: Option<PathBuf>,
}

impl FileBackup {
    pub(crate) fn restore(&self) -> Result<()> {
        if let Some(bak) = &self.backup_path {
            fs::rename(bak, &self.target).with_context(|| {
                format!(
                    "restore {} from backup {}",
                    self.target.display(),
                    bak.display()
                )
            })?;
        } else {
            fs::remove_file(&self.target)?;
        }
        Ok(())
    }

    pub(crate) fn commit(self) {
        if let Some(bak) = self.backup_path {
            let _ = fs::remove_file(bak);
        }
    }
}

pub(crate) fn validate_hyprland_reload(
    reload_ok: bool,
    reload_msg: &str,
    configerrors_ok: bool,
    configerrors_stdout: &str,
) -> Result<()> {
    if !reload_ok {
        bail!("hyprctl reload failed: {reload_msg}");
    }
    if !configerrors_ok {
        bail!("hyprctl configerrors exited with non-zero status");
    }
    let trimmed = configerrors_stdout.trim();
    if !trimmed.is_empty() {
        bail!("hyprctl configerrors reported errors:\n{trimmed}");
    }
    Ok(())
}

fn render_marked_block(existing: &str, start: &str, end: &str, content: &str) -> Result<String> {
    let mut out_lines = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        if line == start {
            if skipping {
                bail!(
                    "malformed marker block: nested or duplicate start marker '{start}' without closing '{end}'"
                );
            }
            skipping = true;
            continue;
        }
        if line == end {
            if !skipping {
                bail!(
                    "malformed marker block: closing marker '{end}' without matching '{start}'"
                );
            }
            skipping = false;
            continue;
        }
        if !skipping {
            out_lines.push(line);
        }
    }
    if skipping {
        bail!(
            "malformed marker block: start marker '{start}' is missing closing marker '{end}'"
        );
    }
    while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
        out_lines.pop();
    }
    let mut result = out_lines.join("\n");
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    result.push_str(start);
    result.push('\n');
    result.push_str(content);
    result.push('\n');
    result.push_str(end);
    result.push('\n');
    Ok(result)
}

pub(crate) fn upsert_marked_block_with_backup(
    path: &Path,
    start: &str,
    end: &str,
    content: &str,
) -> Result<FileBackup> {
    let existed = path.exists();
    let existing = if existed {
        fs::read_to_string(path)
            .with_context(|| format!("read existing config {}", path.display()))?
    } else {
        String::new()
    };

    // Validate markers and build output before touching disk.
    let result = render_marked_block(&existing, start, end, content)
        .with_context(|| format!("refusing to update {}", path.display()))?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let id = ulid::Ulid::new();
    let tmp = path.with_extension(format!("kopipe.{id}.tmp"));
    let backup_path = existed.then(|| path.with_extension(format!("kopipe.{id}.bak")));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("create temporary config {}", tmp.display()))?;
    let replace = (|| -> Result<()> {
        file.write_all(result.as_bytes())?;
        if let Some(bak) = &backup_path {
            let mode = fs::metadata(path)?.permissions().mode() & 0o777;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
            fs::copy(path, bak)
                .with_context(|| format!("create backup {} before editing", bak.display()))?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    let backup = FileBackup {
        target: path.to_owned(),
        backup_path,
    };
    if let Err(err) = replace {
        let _ = fs::remove_file(&tmp);
        backup.commit();
        return Err(err).with_context(|| format!("replace {}", path.display()));
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_marked_block_is_idempotent_and_preserves_surrounding_lines() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-test-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bindings.conf");
        fs::write(&file, "bind = SUPER, Q, killactive\n\n# custom note\n").unwrap();

        let bak1 = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bindd = SUPER CTRL, V, kopipe, exec, kopipe toggle",
        )
        .expect("first upsert");
        bak1.commit();

        let after1 = fs::read_to_string(&file).unwrap();
        assert!(after1.contains("bind = SUPER, Q, killactive"));
        assert!(after1.contains("# custom note"));
        assert!(after1.contains("kopipe toggle"));

        // Second upsert replaces the existing block cleanly without duplicating it.
        let bak2 = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bindd = SUPER CTRL, V, kopipe, exec, kopipe toggle",
        )
        .expect("second upsert");
        bak2.commit();
        let after2 = fs::read_to_string(&file).unwrap();
        assert_eq!(after1, after2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unclosed_or_malformed_markers_without_modifying_file() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-bad-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bindings.conf");
        let original = "bind = SUPER, A, foo\n# >>> kopipe >>>\nbind = SUPER, B, keep-me\n";
        fs::write(&file, original).unwrap();

        let err = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "new content",
        )
        .err()
        .expect("missing end marker must fail");
        assert!(err.to_string().contains("refusing to update"));
        // File must remain completely untouched.
        assert_eq!(fs::read_to_string(&file).unwrap(), original);

        // Stray end marker must also fail.
        assert!(
            render_marked_block(
                "# <<< kopipe <<<\n",
                "# >>> kopipe >>>",
                "# <<< kopipe <<<",
                "x"
            )
            .is_err()
        );
        // Nested start marker must also fail.
        assert!(
            render_marked_block(
                "# >>> kopipe >>>\n# >>> kopipe >>>\n# <<< kopipe <<<\n",
                "# >>> kopipe >>>",
                "# <<< kopipe <<<",
                "x"
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_restores_existing_file_and_removes_new_file_on_rollback() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-bak-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();

        // Case 1: existing file is restored byte-for-byte.
        let existing = dir.join("bindings.lua");
        let original = "o.bind(\"SUPER + Return\", \"Terminal\", \"ghostty\")\n";
        fs::write(&existing, original).unwrap();

        let bak = upsert_marked_block_with_backup(
            &existing,
            "-- >>> kopipe >>>",
            "-- <<< kopipe <<<",
            "bad lua syntax(((",
        )
        .unwrap();
        assert!(
            fs::read_to_string(&existing)
                .unwrap()
                .contains("bad lua syntax")
        );
        bak.restore().unwrap();
        assert_eq!(fs::read_to_string(&existing).unwrap(), original);

        // Case 2: newly created file is removed on rollback.
        let created = dir.join("bindings.conf");
        assert!(!created.exists());
        let bak_new = upsert_marked_block_with_backup(
            &created,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bad conf line",
        )
        .unwrap();
        assert!(created.exists());
        bak_new.restore().unwrap();
        assert!(!created.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_hyprland_reload_and_configerrors() {
        assert!(validate_hyprland_reload(true, "ok", true, "").is_ok());
        assert!(validate_hyprland_reload(true, "ok", true, "   \n").is_ok());
        assert!(validate_hyprland_reload(false, "ipc error", true, "").is_err());
        assert!(validate_hyprland_reload(true, "ok", false, "").is_err());
        let err = validate_hyprland_reload(
            true,
            "ok",
            true,
            "Config error in file bindings.conf at line 12: Invalid dispatcher",
        )
        .unwrap_err();
        assert!(err.to_string().contains("Invalid dispatcher"));
    }
}

