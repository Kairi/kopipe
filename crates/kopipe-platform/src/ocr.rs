//! Text inside images, read by the tesseract command. Blocking.
use anyhow::{Context, Result, bail};
use kopipe_core::{UiLanguage, enlarge_for_ocr};
use std::io::Write;
use std::process::{Command, Stdio};

/// Tesseract's name for the language data that this UI language needs.
pub fn ocr_language_data(language: UiLanguage) -> &'static str {
    match language {
        UiLanguage::Zh => "chi_sim",
        UiLanguage::Ko => "kor",
        UiLanguage::Ja | UiLanguage::En => "jpn",
    }
}

/// The installed languages to read with, such as `jpn+eng`.
pub fn ocr_languages(language: UiLanguage) -> Result<String> {
    let output = tesseract()
        .arg("--list-langs")
        .output()
        .context("tesseract not found (install tesseract-ocr to enable OCR)")?;
    let listed = [output.stdout, output.stderr].map(|out| String::from_utf8_lossy(&out).into_owned());
    let usable: Vec<_> = [ocr_language_data(language), "eng"]
        .into_iter()
        .filter(|name| listed.iter().any(|out| out.lines().any(|line| line.trim() == *name)))
        .collect();
    if usable.is_empty() {
        bail!("tesseract has no language data (run `kopipe doctor`)");
    }
    Ok(usable.join("+"))
}

pub fn read_image_text(image: &[u8], languages: &str) -> Result<String> {
    // Tesseract reads some damaged or very large files that kopipe can't decode.
    let enlarged = enlarge_for_ocr(image);
    let image = enlarged.as_deref().unwrap_or(image);
    let mut child = tesseract()
        .args(["stdin", "stdout", "-l", languages, "--psm", "3"])
        // Without this, Japanese text comes back with a space after every character.
        .args(["-c", "preserve_interword_spaces=1"])
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("start tesseract")?;
    let sent = child.stdin.take().context("tesseract input")?.write_all(image);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("tesseract failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    sent.context("send the image to tesseract")?;
    Ok(tidy(&String::from_utf8_lossy(&output.stdout)))
}

fn tesseract() -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new("tesseract");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// The Japanese data reads plain digits as circled ones.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !out.is_empty() {
            out.push('\n');
        }
        for ch in line.chars() {
            match ch {
                '⓪' => out.push('0'),
                '①'..='⑳' => out.push_str(&(ch as u32 - '①' as u32 + 1).to_string()),
                _ => out.push(ch),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_digits_and_drops_blank_lines() {
        assert_eq!(tidy("支払期限は⑳②⑥年①月③①日\n\n  合計 ⑩⓪ \n"), "支払期限は2026年1月31日\n合計 100");
        assert_eq!(tidy(" \n\u{c}"), "");
    }
}
