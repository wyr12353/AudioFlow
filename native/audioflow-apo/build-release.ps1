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

function Get-CargoTargetDir {
    param([string]$WorkspaceRoot)
    Push-Location $WorkspaceRoot
    $prevEap = $ErrorActionPreference
    try {
        # PowerShell 5.1 treats redirected native stderr as a terminating error
        # when ErrorActionPreference is "Stop".
        $ErrorActionPreference = "Continue"
        $metadata = & cargo metadata --format-version 1 --no-deps 2>$null
        if ($LASTEXITCODE -eq 0 -and $metadata) {
            $json = ($metadata -join "`n")
            if (-not [string]::IsNullOrWhiteSpace($json)) {
                $parsed = $json | ConvertFrom-Json
                if ($parsed.target_directory) {
                    return [string]$parsed.target_directory
                }
            }
        }
    } catch {
    } finally {
        $ErrorActionPreference = $prevEap
        Pop-Location
    }
    if ($env:CARGO_TARGET_DIR) {
        if ([System.IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
            return $env:CARGO_TARGET_DIR
        }
        return (Join-Path $WorkspaceRoot $env:CARGO_TARGET_DIR)
    }
    return (Join-Path $WorkspaceRoot "target")
}

$workspace = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$targetDir = Get-CargoTargetDir $workspace
$probeRoot = Join-Path $workspace "native\audioflow-apo-probe"
$dist = if ([string]::IsNullOrWhiteSpace($OutDir)) {
    Join-Path $workspace "target\dist"
} else {
    $OutDir
}
$nativeDist = Join-Path $dist "native"

$hostBuildArgs = @("build", "--release", "-p", "audioflow-apo-host", "--target-dir", $targetDir)
if ($isCross) {
    $hostBuildArgs += @("--target", $rustTarget)
}
Push-Location $workspace
try {
    & cargo @hostBuildArgs
    if ($LASTEXITCODE -ne 0) {
        throw "AudioFlow APO host build failed ($targetArch)"
    }
} finally {
    Pop-Location
}

& (Join-Path $probeRoot "build.ps1") -ProbeGainDb 0 -Arch $targetArch
if ($LASTEXITCODE -ne 0) {
    throw "AudioFlow APO DLL build failed ($targetArch)"
}

$hostExe = if ($isCross) {
    Join-Path $targetDir "$rustTarget\release\audioflow-apo-host.exe"
} else {
    Join-Path $targetDir "release\audioflow-apo-host.exe"
}

New-Item -ItemType Directory -Path $nativeDist -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $probeRoot "build\AudioFlowApoProbe-pass-through.dll") `
    -Destination (Join-Path $dist "AudioFlowApo.dll") -Force
Copy-Item -LiteralPath $hostExe `
    -Destination (Join-Path $dist "audioflow-apo-host.exe") -Force
Copy-Item -LiteralPath (Join-Path $probeRoot "endpoint-manager.ps1") `
    -Destination (Join-Path $nativeDist "endpoint-manager.ps1") -Force

Write-Host "Native APO release assets ($targetArch) written to $dist"
