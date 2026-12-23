# WinRust Commander's setup: builds Commander and the notes, puts them into one exe.
#   powershell -ExecutionPolicy Bypass -File scripts\build-commander-setup.ps1          for others: stops after 60 days
#   powershell -ExecutionPolicy Bypass -File scripts\build-commander-setup.ps1 -Full    without the limit
param([switch]$Full)
# Its own target folder: the paths of this computer (user name) are cut out of the released programs, which needs other flags.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$env:USERPROFILE\.rustup" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$root=winrust" -join [char]0x1f
if ($Full) { Remove-Item Env:COMMANDER_TRIAL -ErrorAction SilentlyContinue } else { $env:COMMANDER_TRIAL = '1' }
$env:CARGO_TARGET_DIR = "$root\target\setup"
Push-Location $root
try {
    cargo build --release -p rust-explorer -p winrust-notes; if ($LASTEXITCODE) { throw 'build failed' }
    $env:COMMANDER_FILES = "$env:CARGO_TARGET_DIR\release"
    cargo build --release -p commander-setup; if ($LASTEXITCODE) { throw 'setup build failed' }
} finally {
    Pop-Location
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS, Env:CARGO_TARGET_DIR, Env:COMMANDER_FILES, Env:COMMANDER_TRIAL -ErrorAction SilentlyContinue
}
$out = "$root\target\setup\WinRust-Commander-Setup$(if ($Full) { '-Full' }).exe"
Copy-Item "$root\target\setup\release\commander-setup.exe" $out -Force
foreach ($f in $out, "$root\target\setup\release\rust-explorer.exe", "$root\target\setup\release\winrust-notes.exe") {
    if ([Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($f)) -match [regex]::Escape("\$env:USERNAME\")) { throw "$f contains the user name" }
}
Get-FileHash $out -Algorithm SHA256 | Select-Object Hash, Path | Format-List
