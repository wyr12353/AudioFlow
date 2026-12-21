param(
    [ValidateSet("Debug", "Release")]
    [string]$Configuration = "Release",
    [ValidateSet(0, 6)]
    [int]$ProbeGainDb = 0
)

$ErrorActionPreference = "Stop"

$workspace = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$outputDir = Join-Path $PSScriptRoot "build"
New-Item -ItemType Directory -Path $outputDir -Force | Out-Null

$cargoArguments = @("build", "-p", "audioflow-dsp")
if ($Configuration -eq "Release") {
    $cargoArguments += "--release"
}

Push-Location $workspace
try {
    & cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) {
        throw "Rust DSP build failed"
    }
} finally {
    Pop-Location
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw "Visual Studio Installer was not found"
}

$visualStudio = & $vswhere -latest -products * `
    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
    -property installationPath
if (-not $visualStudio) {
    throw "A Visual Studio installation with the MSVC x64 toolchain was not found"
}

$vcvars = Join-Path $visualStudio "VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path -LiteralPath $vcvars)) {
    throw "vcvars64.bat was not found under $visualStudio"
}

$targetProfile = if ($Configuration -eq "Debug") { "debug" } else { "release" }
$rustLib = Join-Path $workspace "target\$targetProfile\audioflow_dsp.lib"
$variant = if ($ProbeGainDb -eq 0) { "pass-through" } else { "peaking-1khz-plus6db" }
$dllPath = Join-Path $outputDir "AudioFlowApoProbe-$variant.dll"
$objPath = Join-Path $outputDir "AudioFlowApo-$variant.obj"

$compileCommand = @(
    "call `"$vcvars`" >nul"
    "cl /nologo /std:c++20 /EHsc /MD /D_WINDLL /DUNICODE /D_UNICODE /DAUDIOFLOW_APO_PROBE_GAIN_DB=$ProbeGainDb /c `"$PSScriptRoot\AudioFlowApo.cpp`" /Fo:`"$objPath`""
    "link /nologo /DLL /OUT:`"$dllPath`" /EXPORT:DllGetClassObject,PRIVATE /EXPORT:DllCanUnloadNow,PRIVATE /EXPORT:DllRegisterServer,PRIVATE /EXPORT:DllUnregisterServer,PRIVATE `"$objPath`" `"$rustLib`" audiobaseprocessingobject.lib audiomediatypecrt.lib ole32.lib propsys.lib uuid.lib legacy_stdio_definitions.lib synchronization.lib ws2_32.lib ntdll.lib userenv.lib advapi32.lib"
)

& cmd.exe /d /s /c ($compileCommand -join " && ")
if ($LASTEXITCODE -ne 0) {
    throw "Native APO probe build failed"
}

$smokeExecutable = Join-Path $outputDir "ApoSmokeTest.exe"
$smokeObject = Join-Path $outputDir "ApoSmokeTest.obj"
$smokeCommand = @(
    "call `"$vcvars`" >nul"
    "cl /nologo /std:c++20 /EHsc /MD /DUNICODE /D_UNICODE /c `"$PSScriptRoot\ApoSmokeTest.cpp`" /Fo:`"$smokeObject`""
    "link /nologo /OUT:`"$smokeExecutable`" `"$smokeObject`" audiomediatypecrt.lib ole32.lib"
    "`"$smokeExecutable`" `"$dllPath`" $ProbeGainDb"
)
& cmd.exe /d /s /c ($smokeCommand -join " && ")
if ($LASTEXITCODE -ne 0) {
    throw "Native APO COM smoke test failed"
}

Write-Host "Built $dllPath with probe gain $ProbeGainDb dB"
