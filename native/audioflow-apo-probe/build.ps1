param(
    [ValidateSet("Debug", "Release")]
    [string]$Configuration = "Release",
    [ValidateSet(0, 6)]
    [int]$ProbeGainDb = 0,
    [ValidateSet("auto", "x64", "arm64")]
    [string]$Arch = "auto"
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
$outputDir = Join-Path $PSScriptRoot "build"
New-Item -ItemType Directory -Path $outputDir -Force | Out-Null

$cargoArguments = @("build", "-p", "audioflow-dsp", "--target-dir", $targetDir)
if ($Configuration -eq "Release") {
    $cargoArguments += "--release"
}
if ($isCross) {
    $cargoArguments += @("--target", $rustTarget)
}

Push-Location $workspace
try {
    & cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) {
        throw "Rust DSP build failed (target=$targetArch)"
    }
} finally {
    Pop-Location
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw "Visual Studio Installer was not found"
}

$requiredComponent = if ($targetArch -eq "arm64") {
    "Microsoft.VisualStudio.Component.VC.Tools.ARM64"
} else {
    "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"
}

$visualStudio = & $vswhere -latest -products * `
    -requires $requiredComponent `
    -property installationPath
if (-not $visualStudio) {
    throw "A Visual Studio installation with $requiredComponent was not found"
}

$vcvarsall = Join-Path $visualStudio "VC\Auxiliary\Build\vcvarsall.bat"
if (-not (Test-Path -LiteralPath $vcvarsall)) {
    throw "vcvarsall.bat was not found under $visualStudio"
}

$vcvarsArg = if ($targetArch -eq "arm64") {
    if ($hostArch -eq "arm64") { "arm64" } else { "amd64_arm64" }
} else {
    if ($hostArch -eq "arm64") { "arm64_amd64" } else { "amd64" }
}

$targetProfile = if ($Configuration -eq "Debug") { "debug" } else { "release" }
$rustLib = if ($isCross) {
    Join-Path $targetDir "$rustTarget\$targetProfile\audioflow_dsp.lib"
} else {
    Join-Path $targetDir "$targetProfile\audioflow_dsp.lib"
}
if (-not (Test-Path -LiteralPath $rustLib -PathType Leaf)) {
    throw "Compiled Rust DSP static library was not found: $rustLib"
}

$variant = if ($ProbeGainDb -eq 0) { "pass-through" } else { "peaking-1khz-plus6db" }
$dllPath = Join-Path $outputDir "AudioFlowApoProbe-$variant.dll"
$objPath = Join-Path $outputDir "AudioFlowApo-$variant.obj"

$compileCommand = @(
    "call `"$vcvarsall`" $vcvarsArg >nul"
    "cl /nologo /std:c++20 /EHsc /MD /D_WINDLL /DUNICODE /D_UNICODE /DAUDIOFLOW_APO_PROBE_GAIN_DB=$ProbeGainDb /c `"$PSScriptRoot\AudioFlowApo.cpp`" /Fo:`"$objPath`""
    "link /nologo /DLL /OUT:`"$dllPath`" /EXPORT:DllGetClassObject,PRIVATE /EXPORT:DllCanUnloadNow,PRIVATE /EXPORT:DllRegisterServer,PRIVATE /EXPORT:DllUnregisterServer,PRIVATE `"$objPath`" `"$rustLib`" audiobaseprocessingobject.lib audiomediatypecrt.lib ole32.lib propsys.lib uuid.lib legacy_stdio_definitions.lib synchronization.lib ws2_32.lib ntdll.lib userenv.lib advapi32.lib"
)

& cmd.exe /d /s /c ($compileCommand -join " && ")
if ($LASTEXITCODE -ne 0) {
    throw "Native APO probe build failed ($targetArch)"
}

$smokeExecutable = Join-Path $outputDir "ApoSmokeTest.exe"
$smokeObject = Join-Path $outputDir "ApoSmokeTest.obj"
$smokeCommand = @(
    "call `"$vcvarsall`" $vcvarsArg >nul"
    "cl /nologo /std:c++20 /EHsc /MD /DUNICODE /D_UNICODE /c `"$PSScriptRoot\ApoSmokeTest.cpp`" /Fo:`"$smokeObject`""
    "link /nologo /OUT:`"$smokeExecutable`" `"$smokeObject`" audiomediatypecrt.lib ole32.lib"
)
if (-not $isCross) {
    $smokeCommand += "`"$smokeExecutable`" `"$dllPath`" $ProbeGainDb"
}
& cmd.exe /d /s /c ($smokeCommand -join " && ")
if ($LASTEXITCODE -ne 0) {
    throw "Native APO COM smoke test failed ($targetArch)"
}
if ($isCross) {
    Write-Host "Compiled ApoSmokeTest.exe ($targetArch); skipping execution on $hostArch host."
}

Write-Host "Built $dllPath ($targetArch) with probe gain $ProbeGainDb dB"
