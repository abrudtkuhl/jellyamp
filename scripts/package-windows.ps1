# Build a portable Windows zip. Run from the repository root:
#   pwsh ./scripts/package-windows.ps1
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$name = "JellyAmp-$version-windows-x86_64"
$dir = Join-Path "dist" $name

cargo build --release --locked

if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory -Force $dir | Out-Null

Copy-Item "target/release/jellyamp.exe" (Join-Path $dir "JellyAmp.exe")
Copy-Item "assets/icon.ico" $dir
Copy-Item "README.md", "LICENSE" $dir

Compress-Archive -Path $dir -DestinationPath "dist/$name.zip" -Force
Write-Host "Built dist/$name.zip"
