param(
    [string]$InstallDir = "$env:ProgramFiles\TTS",
    [switch]$KeepData
)

$ErrorActionPreference = 'Stop'

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'Requesting administrator rights...'
    $args = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    if ($KeepData) { $args += ' -KeepData' }
    Start-Process powershell -Verb RunAs -ArgumentList $args
    exit
}

$target = Join-Path $InstallDir 'tts.exe'
if (Test-Path $target) {
    & $target --uninstall-autostart
}

Get-Process tts -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500

if (Test-Path $InstallDir) {
    Remove-Item $InstallDir -Recurse -Force
}
Remove-Item "$env:APPDATA\TTS\task.xml" -Force -ErrorAction SilentlyContinue

if (-not $KeepData) {
    $data = Join-Path $env:APPDATA 'TTS'
    if (Test-Path $data) {
        $answer = Read-Host "Удалить настройки и историю ($data)? [y/N]"
        if ($answer -match '^[yY]') {
            Remove-Item $data -Recurse -Force
        }
    }
}

Write-Host 'TTS удалён.'
