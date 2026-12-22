$ErrorActionPreference = "Stop"

$Repo = if ($env:KOPIPE_REPO) { $env:KOPIPE_REPO } else { "Kairi/kopipe" }
$BinDir = if ($env:KOPIPE_BIN_DIR) { $env:KOPIPE_BIN_DIR } else { Join-Path $env:LOCALAPPDATA "kopipe\bin" }
$Version = if ($env:KOPIPE_VERSION) { $env:KOPIPE_VERSION } else { "latest" }
$Asset = "kopipe-windows-x86_64.zip"

$Url = if ($Version -eq "latest") {
    "https://github.com/$Repo/releases/latest/download/$Asset"
} else {
    "https://github.com/$Repo/releases/download/$Version/$Asset"
}

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("kopipe-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

function Install-Exe($Source) {
    # Windows cannot overwrite the executable of a running daemon.
    Get-Process kopipe -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $DestExe } |
        Stop-Process -Force -PassThru |
        Wait-Process -Timeout 10
    Copy-Item -Path $Source -Destination $DestExe -Force
}

try {
    $DestExe = Join-Path $BinDir "kopipe.exe"
    Write-Host "==> Installing kopipe (windows/x86_64) to $DestExe"

    $Downloaded = $false
    try {
        $ZipPath = Join-Path $TmpDir $Asset
        Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing
        $ShaUrl = "$Url.sha256"
        $ShaPath = Join-Path $TmpDir "$Asset.sha256"
        $HasSha = $false
        try {
            Invoke-WebRequest -Uri $ShaUrl -OutFile $ShaPath -UseBasicParsing
            $HasSha = $true
        } catch {
            $HasSha = $false
        }
        if ($HasSha) {
            $ExpectedSha = ((Get-Content $ShaPath -Raw).Trim() -split "\s+")[0].ToLower()
            $ActualSha = (Get-FileHash $ZipPath -Algorithm SHA256).Hash.ToLower()
            if ($ExpectedSha -ne $ActualSha) {
                throw "Checksum verification failed for $Asset (expected $ExpectedSha, got $ActualSha)"
            }
            Write-Host "==> Verified SHA-256 checksum"
        }
        Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
        Install-Exe (Join-Path $TmpDir "kopipe.exe")
        $Downloaded = $true
    } catch {
        if ($_.Exception.Message -like "Checksum verification failed*") {
            throw
        }
        $Downloaded = $false
    }

    if (-not $Downloaded) {
        $ScriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { (Get-Location).Path }
        $CargoToml = Join-Path $ScriptDir "Cargo.toml"
        if ((Test-Path $CargoToml) -and (Get-Command cargo -ErrorAction SilentlyContinue)) {
            Write-Host "==> Release archive not available yet; building locally with cargo..."
            & cargo build --locked --release --bin kopipe --manifest-path $CargoToml
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build failed with exit code $LASTEXITCODE"
            }
            Install-Exe (Join-Path $ScriptDir "target\release\kopipe.exe")
        } else {
            throw "Failed to download $Url and no local Cargo.toml found. Clone https://github.com/$Repo and run .\install.ps1."
        }
    }

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $PathParts = if ($UserPath) { $UserPath -split ";" } else { @() }
    if ($PathParts -notcontains $BinDir) {
        $NewPath = if ($UserPath) { "$UserPath;$BinDir" } else { $BinDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        $env:Path = "$env:Path;$BinDir"
        Write-Host "==> Added $BinDir to user PATH"
    }

    Write-Host "==> Running kopipe setup..."
    & $DestExe setup @args
    if ($LASTEXITCODE -ne 0) {
        throw "kopipe setup failed with exit code $LASTEXITCODE"
    }
    Write-Host "Clipboard history works without AI setup. You can skip MCP registration."
    Write-Host "Registering unrestricted MCP gives connected tools access to your history."
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $TmpDir
}
