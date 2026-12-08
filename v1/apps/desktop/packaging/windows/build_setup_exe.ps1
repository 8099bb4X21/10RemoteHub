# Build official 10RemoteHub-<PkgVersion>-win-x64-Setup.exe (NSIS) on Windows 11.
# Bundles:
#   - 10RemoteHub.exe (Tauri v2 desktop app)
#   - 10RemoteHubDriverService.exe (install-time official winusb.inf takeover, VB-CABLE setup + audio guard, uninstall auto-restore)
#   - 10remotehub-cli.exe (fast native agent CLI)
#   - vbcable/VBCABLE_Driver_Pack45.zip (official VB-Audio standard VB-CABLE pack AS IS, SHA-256 verified)
#   - resources/NOTICE-vb-cable.txt (VB-Audio Donationware attribution notice)
#   - resources/pinyin-simp-dictionary.txt (offline nine-key Pinyin dictionary)

param(
    [string]$OutDir = "",
    [string]$VbCableZip = "",
    [string]$PkgVersion = "",
    # CI builds validate compilation through the build itself; the full workspace test gate is slow
    # and needs hardware a hosted runner does not have, so it can be skipped explicitly.
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"

$VbCableUrl = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip"
$VbCableExpectedSha256 = "b950e39f01af1d04ea623c8f6d8eb9b6ea5c477c637295fabf20631c85116bfb"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$DesktopDir = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
$V1Dir = (Resolve-Path (Join-Path $DesktopDir "..\..")).Path
if (-not $PkgVersion) {
    $TauriConf = Get-Content (Join-Path $DesktopDir "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
    $PkgVersion = [string]$TauriConf.version
    if ([string]::IsNullOrWhiteSpace($PkgVersion)) {
        throw "tauri.conf.json version is empty"
    }
}
if (-not $OutDir) {
    $OutDir = Join-Path $V1Dir "dist-win"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Remap local build paths out of release binaries for privacy hygiene (CARGO_ENCODED_RUSTFLAGS supports spaces in paths).
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:CARGO_ENCODED_RUSTFLAGS = (@(
    "--remap-path-prefix=$env:USERPROFILE=/home",
    "--remap-path-prefix=$V1Dir=/src"
) -join [char]0x1f)

Write-Host "==> Running workspace tests on Windows..."
Push-Location $V1Dir
try {
    if ($SkipTests) {
        Write-Host "==> Skipping workspace tests (-SkipTests)"
    } else {
        cargo test --workspace
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
    }

    Write-Host "==> Building release 10RemoteHubDriverService.exe and 10remotehub-cli.exe..."
    cargo build --release -p remotehub-win-driver-service --bin 10RemoteHubDriverService -p remotehub-cli --bin 10remotehub-cli
    if ($LASTEXITCODE -ne 0) { throw "cargo build helper binaries failed" }
} finally {
    Pop-Location
}

$WinBinsDir = Join-Path $DesktopDir "src-tauri\win-bins"
$VbCableStageDir = Join-Path $WinBinsDir "vbcable"
New-Item -ItemType Directory -Force -Path $VbCableStageDir | Out-Null
Copy-Item -Force (Join-Path $V1Dir "target\release\10RemoteHubDriverService.exe") (Join-Path $WinBinsDir "10RemoteHubDriverService.exe")
Copy-Item -Force (Join-Path $V1Dir "target\release\10remotehub-cli.exe") (Join-Path $WinBinsDir "10remotehub-cli.exe")

$StagedVbCableZip = Join-Path $VbCableStageDir "VBCABLE_Driver_Pack45.zip"
if ($VbCableZip -and (Test-Path $VbCableZip)) {
    Write-Host "==> Staging provided official VB-CABLE archive: $VbCableZip"
    Copy-Item -Force $VbCableZip $StagedVbCableZip
} else {
    Write-Host "==> Downloading official VB-CABLE archive (AS IS, Donationware by VB-Audio)..."
    Invoke-WebRequest -Uri $VbCableUrl -OutFile $StagedVbCableZip -UseBasicParsing
}
$ActualVbSha = (Get-FileHash -Path $StagedVbCableZip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($ActualVbSha -ne $VbCableExpectedSha256) {
    Remove-Item -Force -ErrorAction SilentlyContinue $StagedVbCableZip
    throw "VB-CABLE archive SHA-256 mismatch! expected=$VbCableExpectedSha256 actual=$ActualVbSha"
}
Write-Host "==> Verified official VB-CABLE archive SHA-256: $ActualVbSha"

# Dynamic Tauri config override mapping helper executables & bundled VB-CABLE straight into $INSTDIR
$OverridePath = Join-Path $DesktopDir "src-tauri\tauri.windows-release.json"
$OverrideJson = @{
    bundle = @{
        # Shown as the installer's agree-to-continue page: what gets installed and its effects.
        licenseFile = "nsis/install-notice.txt"
        resources = @{
            "resources/pinyin-simp-dictionary.txt" = "resources/pinyin-simp-dictionary.txt"
            "resources/LICENSE-pinyin-simp.txt" = "resources/LICENSE-pinyin-simp.txt"
            "resources/AUTHORS-pinyin-simp.txt" = "resources/AUTHORS-pinyin-simp.txt"
            "resources/NOTICE-codec-g7221.md" = "resources/NOTICE-codec-g7221.md"
            "resources/NOTICE-codec-msbc.md" = "resources/NOTICE-codec-msbc.md"
            "resources/COPYING.LGPLv2.1" = "resources/COPYING.LGPLv2.1"
            "resources/NOTICE-vb-cable.txt" = "resources/NOTICE-vb-cable.txt"
            "resources/NOTICE-bt-dongle-firmware.txt" = "resources/NOTICE-bt-dongle-firmware.txt"
            "resources/THIRD_PARTY_NOTICES.txt" = "resources/THIRD_PARTY_NOTICES.txt"
            "resources/winuhid/WinUHid.dll" = "winuhid/WinUHid.dll"
            "resources/winuhid/LICENSE-WinUHid" = "winuhid/LICENSE-WinUHid"
            "win-bins/10RemoteHubDriverService.exe" = "10RemoteHubDriverService.exe"
            "win-bins/10remotehub-cli.exe" = "10remotehub-cli.exe"
            "win-bins/vbcable/VBCABLE_Driver_Pack45.zip" = "vbcable/VBCABLE_Driver_Pack45.zip"
        }
    }
} | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText($OverridePath, $OverrideJson, (New-Object System.Text.UTF8Encoding($false)))

Write-Host "==> Building Tauri v2 NSIS Setup.exe..."
Push-Location $DesktopDir
try {
    pnpm install --registry=https://registry.npmmirror.com
    if ($LASTEXITCODE -ne 0) { throw "pnpm install failed" }
    pnpm test
    if ($LASTEXITCODE -ne 0) { throw "pnpm test failed" }
    pnpm tauri build --bundles nsis --config $OverridePath
    if ($LASTEXITCODE -ne 0) { throw "pnpm tauri build failed" }
} finally {
    Pop-Location
    Remove-Item -Force -ErrorAction SilentlyContinue $OverridePath
}

$NsisDir = Join-Path $DesktopDir "src-tauri\target\release\bundle\nsis"
$Exe = Get-ChildItem -Path $NsisDir -Filter "*-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $Exe) {
    throw "NSIS installer not found in $NsisDir"
}

$FinalExe = Join-Path $OutDir "10RemoteHub-$PkgVersion-win-x64-Setup.exe"
Copy-Item -Force $Exe.FullName $FinalExe

Write-Host "==> Running smoke tests..."
& (Join-Path $DesktopDir "src-tauri\target\release\10RemoteHub.exe") --smoke
if ($LASTEXITCODE -ne 0) { throw "10RemoteHub.exe --smoke failed" }
& (Join-Path $WinBinsDir "10RemoteHubDriverService.exe") --smoke
if ($LASTEXITCODE -ne 0) { throw "10RemoteHubDriverService.exe --smoke failed" }
& (Join-Path $WinBinsDir "10remotehub-cli.exe") actions kinds --json | Out-Null
if ($LASTEXITCODE -ne 0) { throw "10remotehub-cli.exe smoke failed" }

Write-Host "Built official Windows installer: $FinalExe"
