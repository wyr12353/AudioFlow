param(
    [ValidateSet("auto", "x64", "arm64")]
    [string]$Arch = "auto",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

$hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
$targetArch = if ($Arch -eq "auto") { $hostArch } else { $Arch }
$isCross = $targetArch -ne $hostArch
$rustTarget = if ($targetArch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }

$workspace = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$probeRoot = Join-Path $workspace "native\audioflow-apo-probe"
$dist = if ([string]::IsNullOrWhiteSpace($OutDir)) {
    Join-Path $workspace "target\dist"
} else {
    $OutDir
}
$nativeDist = Join-Path $dist "native"

$hostBuildArgs = @("build", "--release", "-p", "audioflow-apo-host")
if ($isCross) {
    $hostBuildArgs += @("--target", $rustTarget)
}
& cargo @hostBuildArgs
if ($LASTEXITCODE -ne 0) {
    throw "AudioFlow APO host build failed ($targetArch)"
}

& (Join-Path $probeRoot "build.ps1") -ProbeGainDb 0 -Arch $targetArch
if ($LASTEXITCODE -ne 0) {
    throw "AudioFlow APO DLL build failed ($targetArch)"
}

$hostExe = if ($isCross) {
    Join-Path $workspace "target\$rustTarget\release\audioflow-apo-host.exe"
} else {
    Join-Path $workspace "target\release\audioflow-apo-host.exe"
}

New-Item -ItemType Directory -Path $nativeDist -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $probeRoot "build\AudioFlowApoProbe-pass-through.dll") `
    -Destination (Join-Path $dist "AudioFlowApo.dll") -Force
Copy-Item -LiteralPath $hostExe `
    -Destination (Join-Path $dist "audioflow-apo-host.exe") -Force
Copy-Item -LiteralPath (Join-Path $probeRoot "endpoint-manager.ps1") `
    -Destination (Join-Path $nativeDist "endpoint-manager.ps1") -Force

Write-Host "Native APO release assets ($targetArch) written to $dist"
