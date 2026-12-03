# Package the five release executables built by Cargo on a native x64 runner.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "../..")
$metadata = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "Could not read package metadata" }
$name = "Peelwell-$($metadata.packages[0].version)-windows-x86_64"
$stage = [IO.Directory]::CreateTempSubdirectory("peelwell-")
try {
    $root = New-Item -ItemType Directory -Path (Join-Path $stage $name)
    foreach ($program in "peelwell", "peelwell-device", "peelwell-order", "peelwell-layers", "peelwell-mcp") {
        Copy-Item (Join-Path $metadata.target_directory "release/$program.exe") $root
    }
    Copy-Item LICENSE, THIRD_PARTY.md, README.md $root
    $licenses = New-Item -ItemType Directory -Path (Join-Path $root "licenses")
    Copy-Item assets/fonts/OFL.txt, licenses/CRATES.md $licenses
    New-Item -ItemType Directory -Force -Path dist | Out-Null
    Compress-Archive -Path $root -DestinationPath "dist/$name.zip" -Force
    Expand-Archive "dist/$name.zip" (Join-Path $stage "verify")
    # Isolate both the native storage paths and HOME for the packaged smoke test.
    $env:HOME = (New-Item -ItemType Directory -Path (Join-Path $stage "home")).FullName
    $env:APPDATA = Join-Path $env:HOME "Roaming"
    $env:LOCALAPPDATA = Join-Path $env:HOME "Local"
    foreach ($variable in "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME") {
        [Environment]::SetEnvironmentVariable($variable, $null)
    }
    $env:PEELWELL_SIMULATED_PRINTER = "ok"
    $catalogue = & (Join-Path $stage "verify/$name/peelwell-device.exe") models --markdown
    if ($LASTEXITCODE -ne 0 -or (Compare-Object (Get-Content docs/compatibility.md) $catalogue -SyncWindow 0)) {
        throw "Packaged catalogue differs from docs/compatibility.md"
    }
    python packaging/check-window.py (Join-Path $stage "verify/$name/peelwell.exe")
    if ($LASTEXITCODE -ne 0) { throw "Packaged window check failed" }
} finally {
    Remove-Item -Recurse -Force $stage
}
