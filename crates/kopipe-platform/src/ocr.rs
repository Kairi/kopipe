//! Text inside images, read by the tesseract command. Blocking.
use anyhow::{Context, Result, bail};
use kopipe_core::{UiLanguage, enlarge_for_ocr_tiles};
use std::io::Write;
use std::process::{Command, Stdio};

/// Tesseract's names for the data that this UI language needs besides English. One of them is enough.
pub fn ocr_language_data(language: UiLanguage) -> &'static [&'static str] {
    match language {
        UiLanguage::En => &[],
        UiLanguage::Ja => &["jpn"],
        UiLanguage::Zh => &["chi_sim", "chi_tra"],
        UiLanguage::Ko => &["kor"],
    }
}

/// The installed languages to read with, such as `jpn+eng`.
pub fn ocr_languages(language: UiLanguage) -> Result<String> {
    let output = tesseract()
        .arg("--list-langs")
        .output()
        .context("tesseract not found (install tesseract-ocr to enable OCR)")?;
    let listed = [output.stdout, output.stderr].map(|out| String::from_utf8_lossy(&out).into_owned()).join("\n");
    let usable = choose_languages(&listed, language);
    if usable.is_empty() {
        bail!("tesseract has no language data (run `kopipe doctor`)");
    }
    Ok(usable.join("+"))
}

/// English, and the language of the interface. If its data is missing, another language that someone
/// has installed. Every further one would make the reading slower and less exact.
fn choose_languages(listed: &str, language: UiLanguage) -> Vec<&'static str> {
    let installed = |names: &[&'static str]| -> Vec<_> {
        names.iter().copied().filter(|name| listed.lines().any(|line| line.trim() == *name)).collect()
    };
    let mut usable = [language, UiLanguage::Ja, UiLanguage::Zh, UiLanguage::Ko]
        .into_iter()
        .map(|language| installed(ocr_language_data(language)))
        .find(|names| !names.is_empty())
        .unwrap_or_default();
    usable.extend(installed(&["eng"]));
    usable
}

pub fn read_image_text(image: &[u8], languages: &str) -> Result<String> {
    // Tesseract reads some damaged or very large files that kopipe can't decode.
    match enlarge_for_ocr_tiles(image) {
        Ok(tiles) if !tiles.is_empty() => {
            let mut parts = Vec::with_capacity(tiles.len());
            for tile in &tiles {
                let text = run_tesseract(tile, languages)?;
                if !text.is_empty() {
                    parts.push(text);
                }
            }
            Ok(parts.join("\n"))
        }
        _ => run_tesseract(image, languages),
    }
}

fn run_tesseract(image: &[u8], languages: &str) -> Result<String> {
    // Automatic layout (3) keeps columns apart, but takes large Korean letters for pictures and drops them.
    let layout = if languages.contains("kor") { "4" } else { "3" };
    let mut child = tesseract()
        .args(["stdin", "stdout", "-l", languages, "--psm", layout])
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
    fn reads_with_the_language_of_the_interface_or_another_installed_one() {
        let all = "List of available languages (6):\nchi_sim\nchi_tra\neng\njpn\nkor\nosd\n";
        for (listed, language, usable) in [
            (all, UiLanguage::Ja, "jpn+eng"),
            (all, UiLanguage::Zh, "chi_sim+chi_tra+eng"),
            (all, UiLanguage::Ko, "kor+eng"),
            (all, UiLanguage::En, "jpn+eng"),
            ("chi_tra\r\neng\r\n", UiLanguage::Zh, "chi_tra+eng"),
            ("eng\nkor", UiLanguage::En, "kor+eng"),
            ("eng\nosd", UiLanguage::Ko, "eng"),
            ("jpn_vert", UiLanguage::Ja, ""),
        ] {
            assert_eq!(choose_languages(listed, language).join("+"), usable, "{language:?} {listed}");
        }
    }

    #[test]
    fn restores_digits_and_drops_blank_lines() {
        assert_eq!(tidy("支払期限は⑳②⑥年①月③①日\n\n  合計 ⑩⓪ \n"), "支払期限は2026年1月31日\n合計 100");
        assert_eq!(tidy(" \n\u{c}"), "");
    }
}
