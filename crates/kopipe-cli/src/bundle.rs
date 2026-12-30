use anyhow::{Context, Result};
use kopipe_core::{BuiltinContext, BundleContent, KopipeConfig, SharedBundle};
use kopipe_store::Store;
use serde_json::{Value, json};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use ulid::Ulid;

use crate::mcp::base64_encode;

pub fn parse_share_id(raw: &str) -> Result<Ulid> {
    let id = Ulid::from_string(raw).context("Invalid bundle or share ID")?;
    // The ULID decoder truncates overflow in the first base32 digit.
    anyhow::ensure!(
        id.to_string().eq_ignore_ascii_case(raw),
        "Invalid bundle or share ID"
    );
    Ok(id)
}

pub fn read_share(id: Ulid) -> Result<SharedBundle> {
    let config = KopipeConfig::load().context("Cannot read bundle image limit")?;
    Store::read_shared_bundle(id, config.mcp.max_image_bytes)?.context("Shared bundle not found")
}

pub enum Output {
    Text,
    Json { out: Option<PathBuf> },
}

fn create_private_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
        .open(path)
        .with_context(|| format!("Cannot create {}", path.display()))
}

fn create_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    let created = DirBuilder::new().mode(0o700).create(dir);
    #[cfg(not(unix))]
    let created = DirBuilder::new().create(dir);
    created.with_context(|| format!("Cannot create new directory {}", dir.display()))
}

fn has_images(bundle: &SharedBundle) -> bool {
    bundle
        .entries
        .iter()
        .any(|entry| matches!(entry, BundleContent::Image { .. }))
}

fn remove_created(files: Vec<PathBuf>, dir: &Path) {
    for path in files {
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_dir(dir);
}

fn write_png(dir: &Path, png: &[u8], created: &mut Vec<PathBuf>) -> Result<PathBuf> {
    let path = dir.join(format!("image-{:03}.png", created.len() + 1));
    let mut file = create_private_file(&path)?;
    created.push(path.clone());
    file.write_all(png)
        .with_context(|| format!("Cannot write {}", path.display()))?;
    Ok(path)
}

fn json_entries(bundle: &SharedBundle, out: Option<&Path>) -> Result<Vec<Value>> {
    let out = out.filter(|_| has_images(bundle));
    if let Some(dir) = out {
        anyhow::ensure!(dir.to_str().is_some(), "--out must be a UTF-8 path");
        create_private_dir(dir)?;
    }

    let mut created = Vec::new();
    let entries: Result<Vec<_>> = bundle
        .entries
        .iter()
        .map(|entry| match (entry, out) {
            (BundleContent::Text { kind, text }, _) => Ok(json!({ "kind": kind, "text": text })),
            (BundleContent::Image { png }, None) => Ok(json!({
                "kind": "image", "mime_type": "image/png", "data": base64_encode(png)
            })),
            (BundleContent::Image { png }, Some(dir)) => {
                let path = write_png(dir, png, &mut created)?;
                Ok(json!({ "kind": "image", "mime_type": "image/png", "path": path }))
            }
        })
        .collect();

    if entries.is_err()
        && let Some(dir) = out
    {
        remove_created(created, dir);
    }
    entries
}

pub fn print_share(id: Ulid, output: Output) -> Result<()> {
    let bundle = read_share(id)?;
    if let Output::Json { out } = output {
        let entries = json_entries(&bundle, out.as_deref())?;
        return print_json(&json!({
            "id": bundle.id, "name": bundle.name, "tried": bundle.tried,
            "next": bundle.next, "entries": entries
        }));
    }
    println!("{} ({})", bundle.name, bundle.id);
    println!("Tried: {}\nNext: {}", bundle.tried, bundle.next);
    for (index, entry) in bundle.entries.iter().enumerate() {
        let number = index + 1;
        match entry {
            BundleContent::Text { kind, text } => {
                println!("\n[{number} {}]\n{text}", kind.as_str())
            }
            BundleContent::Image { png } => {
                println!(
                    "\n[{number} image]\ndata:image/png;base64,{}",
                    base64_encode(png)
                );
            }
        }
    }
    Ok(())
}

/// Writes the Markdown file and an `images` folder beside it. Never replaces anything.
fn write_markdown(bundle: &SharedBundle, out: &Path) -> Result<(PathBuf, Vec<PathBuf>)> {
    anyhow::ensure!(out.to_str().is_some(), "--out must be a UTF-8 path");
    let path = if out.is_dir() {
        out.join(format!("bundle-{}.md", bundle.id))
    } else {
        out.to_path_buf()
    };
    let mut file = create_private_file(&path)?;
    let dir = path.with_file_name("images");
    // From here on, a failure removes only what this call created.
    if has_images(bundle)
        && let Err(err) = create_private_dir(&dir)
    {
        let _ = fs::remove_file(&path);
        return Err(err);
    }

    let mut images = Vec::new();
    let mut links = Vec::new();
    let written = bundle
        .entries
        .iter()
        .try_for_each(|entry| {
            if let BundleContent::Image { png } = entry {
                let saved = write_png(&dir, png, &mut images)?;
                let name = saved.file_name().unwrap_or_default().to_string_lossy();
                links.push(format!("images/{name}"));
            }
            Ok(())
        })
        .and_then(|()| {
            writeln!(file, "{}", bundle.to_markdown(Some(&links)))
                .with_context(|| format!("Cannot write {}", path.display()))
        });
    if let Err(err) = written {
        let _ = fs::remove_file(&path);
        if has_images(bundle) {
            remove_created(images, &dir);
        }
        return Err(err);
    }
    Ok((path, images))
}

pub fn export_share(id: Ulid, out: Option<PathBuf>, as_json: bool) -> Result<()> {
    let bundle = read_share(id)?;
    let Some(out) = out else {
        let markdown = bundle.to_markdown(None);
        if as_json {
            print_json(&json!({ "id": bundle.id, "name": bundle.name, "markdown": markdown }))?;
        } else {
            println!("{markdown}");
        }
        return Ok(());
    };
    let (path, images) = write_markdown(&bundle, &out)?;
    if as_json {
        print_json(&json!({ "id": bundle.id, "name": bundle.name, "path": path, "images": images }))?;
    } else {
        println!("Exported bundle to {}", path.display());
        if !images.is_empty() {
            println!("Saved {} image(s) in {}", images.len(), path.with_file_name("images").display());
        }
    }
    Ok(())
}

fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn local_datetime(epoch_ms: i64) -> String {
    // The template formats a given time as UTC, so shift it first.
    let local_ms = epoch_ms + kopipe_core::local_utc_offset_ms_for_timestamp(epoch_ms);
    let ctx = BuiltinContext { now_epoch_secs: Some(local_ms.div_euclid(1000)), ..Default::default() };
    kopipe_core::expand_template("{{datetime}}", &Default::default(), &ctx)
}

pub fn list_bundles(as_json: bool) -> Result<()> {
    let bundles = Store::open_default()?.find_bundles("", false)?;
    if as_json {
        let rows: Vec<_> = bundles
            .iter()
            .map(|b| {
                json!({
                    "id": b.id, "name": b.name, "entry_count": b.entry_count,
                    "updated_at_ms": b.updated_at_ms, "share_id": b.share_id
                })
            })
            .collect();
        return print_json(&json!(rows));
    }
    if bundles.is_empty() {
        println!("No bundles yet. Create one in Kopipe with Ctrl+B.");
    }
    for (index, b) in bundles.iter().enumerate() {
        println!(
            "{:>2}. {} ({} item{}, updated {}) — id={}{}",
            index + 1,
            b.name.split_whitespace().collect::<Vec<_>>().join(" "),
            b.entry_count,
            if b.entry_count == 1 { "" } else { "s" },
            local_datetime(b.updated_at_ms),
            b.id,
            b.share_id.map(|id| format!(" share={id}")).unwrap_or_default()
        );
    }
    Ok(())
}

/// Accepts the private bundle ID or the active share ID.
pub fn revoke_share(id: Ulid, as_json: bool) -> Result<()> {
    let store = Store::open_default()?;
    let bundle = store
        .find_bundles("", false)?
        .into_iter()
        .find(|b| b.id == id || b.share_id == Some(id))
        .with_context(|| format!("No bundle or active share with ID {id}"))?;
    let share_id = bundle
        .share_id
        .with_context(|| format!("Bundle {id} is not shared"))?;
    store.revoke_bundle(bundle.id, bundle.revision)?;
    if as_json {
        print_json(&json!({ "ok": true, "id": bundle.id, "share_id": share_id }))
    } else {
        println!("Revoked share {share_id}. The bundle stays private. Copies already read cannot be recalled.");
        Ok(())
    }
}
