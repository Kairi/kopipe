use anyhow::{Context, Result, ensure};
#[cfg(unix)]
use std::fs;
use std::path::Path;

#[cfg(target_os = "linux")]
pub(super) fn install(exe: &Path, _: &Path) -> Result<()> {
    let data = kopipe_core::default_data_dir();
    let apps = data
        .parent()
        .context("Missing data directory")?
        .join("applications");
    fs::create_dir_all(&apps)?;
    let file = apps.join("dev.kopipe.Kopipe.desktop");
    let path = exe.to_str().context("Launcher needs a UTF-8 path")?;
    ensure!(!path.contains(['\n', '\r']), "Invalid launcher path");
    // Exec is unescaped twice by desktop entry readers. Escape field codes too.
    let path = path
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('$', r"\\$")
        .replace('`', r"\\`")
        .replace('%', "%%");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Kopipe\nComment=Search clipboard history\nExec=\"{path}\" toggle\nIcon=edit-paste\nTerminal=false\nCategories=Utility;\n"
    );
    if file.try_exists()? {
        ensure!(
            fs::read_to_string(&file)? == entry,
            "Kept existing launcher at {}",
            file.display()
        );
    } else {
        use std::io::Write;
        fs::File::create_new(file)?.write_all(entry.as_bytes())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn install(exe: &Path, home: &Path) -> Result<()> {
    let apps = home.join("Applications");
    fs::create_dir_all(&apps)?;
    let app = apps.join("Kopipe.app");
    ensure!(!app.try_exists()?, "Kept existing {}", app.display());
    let path = exe.to_str().context("Launcher needs a UTF-8 path")?;
    ensure!(!path.contains(['\n', '\r']), "Invalid launcher path");
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    let script =
        format!(r#"do shell script (quoted form of "{escaped}") & " toggle >/dev/null 2>&1 &""#);
    let status = std::process::Command::new("/usr/bin/osacompile")
        .arg("-o")
        .arg(app)
        .arg("-e")
        .arg(script)
        .status()?;
    ensure!(status.success(), "Could not create Kopipe.app");
    Ok(())
}

#[cfg(windows)]
pub(super) fn install(exe: &Path, _: &Path) -> Result<()> {
    let root = std::env::var_os("SystemRoot").context("Missing SystemRoot")?;
    let ps = Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = r#"
        $ErrorActionPreference = 'Stop'
        $path = Join-Path ([Environment]::GetFolderPath('Programs')) 'Kopipe.lnk'
        $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($path)
        if (Test-Path -LiteralPath $path) {
            if ($shortcut.TargetPath -ne $env:KOPIPE_LAUNCH_EXE -or $shortcut.Arguments -ne 'toggle') { throw 'Kept existing Kopipe shortcut' }
        } else {
            $shortcut.TargetPath = $env:KOPIPE_LAUNCH_EXE
            $shortcut.Arguments = 'toggle'
            $shortcut.WindowStyle = 7
            $shortcut.Save()
        }
    "#;
    let status = std::process::Command::new(ps)
        .env("KOPIPE_LAUNCH_EXE", exe)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .status()?;
    ensure!(status.success(), "Could not create Start menu shortcut");
    Ok(())
}
