<#
.SYNOPSIS
    Builds a single-file portable DiskPulse.exe for Windows x64.
    Works out of the box with either MSVC (Visual Studio Build Tools) or self-contained Rust GNU/LLVM (no Visual Studio needed).
#>
$ErrorActionPreference = "Stop"

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $cargoBin) {
    $env:Path = "$cargoBin;$env:Path"
}

$hostTuple = (rustc -vV | Select-String "^host:").ToString().Split(":")[1].Trim()
Write-Host "Detected Rust host: $hostTuple" -ForegroundColor Cyan

if ($hostTuple -like "*msvc*") {
    cargo test
    cargo build --release
    $srcExe = "target\release\diskpulse.exe"
} else {
    # Self-contained UCRT build using rustup's bundled rust-lld (zero Visual Studio / external GCC needed!)
    $tcRoot = Join-Path $env:USERPROFILE ".rustup\toolchains\stable-$hostTuple\lib\rustlib"
    $gnullvmLibs = Join-Path $tcRoot "x86_64-pc-windows-gnullvm\lib\self-contained"
    $gnuLibs = Join-Path $tcRoot "x86_64-pc-windows-gnu\lib\self-contained"
    $lld = Join-Path $tcRoot "x86_64-pc-windows-gnu\bin\rust-lld.exe"

    if (-not (Test-Path $gnullvmLibs)) {
        Write-Host "Installing x86_64-pc-windows-gnullvm target & self-contained libs..." -ForegroundColor Yellow
        rustup target add x86_64-pc-windows-gnullvm
        rustup component add rust-mingw --target x86_64-pc-windows-gnullvm
    }

    $env:RUSTFLAGS = "-C linker=$lld -C linker-flavor=ld.lld -C link-self-contained=yes -L native=$gnullvmLibs -L native=$gnuLibs"
    cargo test --target x86_64-pc-windows-gnullvm
    cargo build --release --target x86_64-pc-windows-gnullvm
    $srcExe = "target\x86_64-pc-windows-gnullvm\release\diskpulse.exe"
}

New-Item -ItemType Directory -Force -Path "dist" | Out-Null
Copy-Item $srcExe "dist\DiskPulse.exe" -Force
$info = Get-Item "dist\DiskPulse.exe"
Write-Host ("Built portable binary: {0} ({1:N2} MB)" -f $info.FullName, ($info.Length / 1MB)) -ForegroundColor Green
