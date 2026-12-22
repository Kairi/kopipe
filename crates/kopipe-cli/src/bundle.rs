use anyhow::{Context, Result};
use kopipe_core::{BundleContent, KopipeConfig, SharedBundle};
use kopipe_store::Store;
use serde_json::{Value, json};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use ulid::Ulid;

use crate::mcp::base64_encode;

pub fn parse_share_id(raw: &str) -> Result<Ulid> {
    let id = Ulid::from_string(raw).context("Invalid bundle share ID")?;
    // The ULID decoder truncates overflow in the first base32 digit.
    anyhow::ensure!(
        id.to_string().eq_ignore_ascii_case(raw),
        "Invalid bundle share ID"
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

fn write_png(dir: &Path, png: &[u8], created: &mut Vec<PathBuf>) -> Result<PathBuf> {
    let path = dir.join(format!("image-{:03}.png", created.len() + 1));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&path)
        .with_context(|| format!("Cannot create {}", path.display()))?;
    created.push(path.clone());
    file.write_all(png)
        .with_context(|| format!("Cannot write {}", path.display()))?;
    Ok(path)
}

fn json_entries(bundle: &SharedBundle, out: Option<&Path>) -> Result<Vec<Value>> {
    let out = out.filter(|_| {
        bundle
            .entries
            .iter()
            .any(|entry| matches!(entry, BundleContent::Image { .. }))
    });
    if let Some(dir) = out {
        anyhow::ensure!(dir.to_str().is_some(), "--out must be a UTF-8 path");
        #[cfg(unix)]
        let created = DirBuilder::new().mode(0o700).create(dir);
        #[cfg(not(unix))]
        let created = DirBuilder::new().create(dir);
        created.with_context(|| format!("Cannot create new directory {}", dir.display()))?;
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
        for path in created {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(dir);
    }
    entries
}

pub fn print_share(id: Ulid, output: Output) -> Result<()> {
    let bundle = read_share(id)?;
    if let Output::Json { out } = output {
        let entries = json_entries(&bundle, out.as_deref())?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "id": bundle.id, "name": bundle.name, "tried": bundle.tried,
                "next": bundle.next, "entries": entries
            }))?
        );
        return Ok(());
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
