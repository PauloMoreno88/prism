# Installs Prism for the current user (no admin):
#   - copies the release build to %LOCALAPPDATA%\Programs\Prism\prism.exe
#   - creates a Start Menu shortcut (makes it searchable and pinnable)
# Usage: powershell -ExecutionPolicy Bypass -File scripts\install.ps1 [-Build] [-Launch]
param([switch]$Build, [switch]$Launch)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
if ($Build) {
    Push-Location $root
    try { cargo build --release } finally { Pop-Location }
}
$src = Join-Path $root 'target\release\prism.exe'
if (-not (Test-Path $src)) { throw "Build not found: $src (run with -Build)" }

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Prism'
$exe = Join-Path $dir 'prism.exe'
New-Item -ItemType Directory -Force $dir | Out-Null

# Replace a running copy.
Get-Process prism -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep -Milliseconds 300
Copy-Item $src $exe -Force

$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Prism.lnk'
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($lnk)
$sc.TargetPath = $exe
$sc.WorkingDirectory = $dir
$sc.IconLocation = "$exe,0"
$sc.Description = 'Prism - GitHub pull requests on your taskbar'
$sc.Save()

Write-Host "Installed: $exe"
Write-Host "Shortcut:  $lnk"
if ($Launch) { Start-Process $exe }
