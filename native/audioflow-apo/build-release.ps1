$ErrorActionPreference = "Stop"

$workspace = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$probeRoot = Join-Path $workspace "native\audioflow-apo-probe"
$dist = Join-Path $workspace "target\dist"
$nativeDist = Join-Path $dist "native"

& cargo build --release -p audioflow-apo-host
if ($LASTEXITCODE -ne 0) {
    throw "AudioFlow APO host build failed"
}

& (Join-Path $probeRoot "build.ps1") -ProbeGainDb 0
if ($LASTEXITCODE -ne 0) {
    throw "AudioFlow APO DLL build failed"
}

New-Item -ItemType Directory -Path $nativeDist -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $probeRoot "build\AudioFlowApoProbe-pass-through.dll") `
    -Destination (Join-Path $dist "AudioFlowApo.dll") -Force
Copy-Item -LiteralPath (Join-Path $workspace "target\release\audioflow-apo-host.exe") `
    -Destination (Join-Path $dist "audioflow-apo-host.exe") -Force
Copy-Item -LiteralPath (Join-Path $probeRoot "endpoint-manager.ps1") `
    -Destination (Join-Path $nativeDist "endpoint-manager.ps1") -Force

Write-Host "Native APO release assets written to $dist"
