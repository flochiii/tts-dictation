$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

cargo build --release
$exe = 'target\release\tts.exe'
if (-not (Test-Path $exe)) { throw 'release build failed' }

$dist = 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item $exe (Join-Path $dist 'TTS.exe') -Force

$size = [math]::Round((Get-Item $exe).Length / 1MB, 2)
Write-Host "Готово: dist\TTS.exe ($size МБ)"
