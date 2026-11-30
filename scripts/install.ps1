param(
    [string]$Source = "$PSScriptRoot\..\target\release\tts.exe",
    [string]$InstallDir = "$env:ProgramFiles\TTS"
)

$ErrorActionPreference = 'Stop'

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'Requesting administrator rights...'
    $args = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    Start-Process powershell -Verb RunAs -ArgumentList $args
    exit
}

if (-not (Test-Path $Source)) {
    throw "Не найден $Source. Сначала выполните: cargo build --release"
}

Write-Host "Установка TTS в $InstallDir"
$running = Get-Process tts -ErrorAction SilentlyContinue
if ($running) {
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 500
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$target = Join-Path $InstallDir 'tts.exe'
Copy-Item $Source $target -Force

# Register autostart (Task Scheduler, HighestAvailable) and start now.
& $target --install-autostart
Start-Process $target
Start-Sleep -Seconds 1

Write-Host ''
Write-Host 'Готово. TTS запущен и будет стартовать при входе.'
Write-Host 'Настройки: правый клик по иконке в трее → «Настройки».'
Write-Host 'Не забудьте вставить ключ Groq и включить модель Whisper в консоли Groq:'
Write-Host '  https://console.groq.com/settings/project/limits'
