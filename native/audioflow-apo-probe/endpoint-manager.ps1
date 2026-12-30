param(
    [ValidateSet("List", "Status", "Install", "InstallBest", "Restore", "RestoreAll", "UninstallEngine", "RefreshEngine")]
    [string]$Action = "List",
    [string]$EndpointGuid,
    [string]$DllPath = "",
    [string]$ExpectedDllSha256 = "",
    [ValidateSet("Auto", "LFX", "GFX", "SFX", "MFX", "EFX")]
    [string]$InstallMode = "Auto",
    [ValidateSet("Keep", "Enable", "Disable")]
    [string]$SetOriginalChild = "Keep",
    [string]$ProbePath = "",
    [switch]$AllowOriginalWrap,
    [switch]$RestartAudio,
    [switch]$Force
)

$ErrorActionPreference = "Stop"

# If an install fails after the unsigned-APO compatibility switch was flipped,
# restore the original value unless another endpoint is still bound to us.
trap {
    # A bare `throw` inside a trap replaces the original message with
    # "ScriptHalted"; rethrow the captured record instead.
    $failure = $_
    if ($Action -eq "Install" -or $Action -eq "InstallBest") {
        try { Restore-ProtectedAudioDgIfUnused } catch { }
    }
    throw $failure
}

$OurClsid = "{92d74466-9ce1-4a7d-a05a-40732cb1898f}"
$DefaultProcessingMode = "{c18e2f7e-933d-4965-b7d1-1eef228d2af3}"
$RenderRoot = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render"
$BackupRoot = "HKLM:\SOFTWARE\AudioFlow\ApoProbe\Endpoints"
$RuntimeDiagnosticsKey = "HKLM:\SOFTWARE\AudioFlow\ApoProbe\Runtime"
$ProtectedAudioDgKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio"
$ProtectedAudioDgBackup = "HKLM:\SOFTWARE\AudioFlow\ApoProbe\ProtectedAudioDg"
$ProtectedApoDir = Join-Path $env:ProgramData "AudioFlow\APO"

function Install-ProtectedApoDll {
    param(
        [Parameter(Mandatory)][string]$SourcePath,
        [Parameter(Mandatory)][string]$ExpectedSha256
    )
    if ($ExpectedSha256 -notmatch '^[0-9a-fA-F]{64}$') {
        throw "An expected SHA-256 digest is required to install the AudioFlow APO DLL"
    }
    $sourceHash = (Get-FileHash -LiteralPath $SourcePath -Algorithm SHA256).Hash
    if (-not [string]::Equals(
            $sourceHash, $ExpectedSha256,
            [StringComparison]::OrdinalIgnoreCase)) {
        throw "The AudioFlow APO DLL failed its integrity check before copying (got $sourceHash)"
    }
    New-Item -ItemType Directory -Path $ProtectedApoDir -Force | Out-Null
    $icacls = Join-Path $env:SystemRoot "System32\icacls.exe"
    & $icacls $ProtectedApoDir /inheritance:r /grant:r `
        "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-544:(OI)(CI)F" `
        "*S-1-5-19:(OI)(CI)RX" "*S-1-5-32-545:(OI)(CI)RX" | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to restrict the protected AudioFlow APO directory"
    }
    # Content-addressed name so a same-version rebuild never overwrites a DLL
    # that audiodg currently has mapped.
    $fileName = "AudioFlowApo-$($ExpectedSha256.Substring(0, 16).ToLowerInvariant()).dll"
    $target = Join-Path $ProtectedApoDir $fileName
    $needsCopy = $true
    if (Test-Path -LiteralPath $target -PathType Leaf) {
        $existingHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
        if ([string]::Equals(
                $existingHash, $ExpectedSha256,
                [StringComparison]::OrdinalIgnoreCase)) {
            $needsCopy = $false
        }
    }
    if ($needsCopy) {
        Copy-Item -LiteralPath $SourcePath -Destination $target -Force
        $copiedHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
        if (-not [string]::Equals(
                $copiedHash, $ExpectedSha256,
                [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
            throw "The copied AudioFlow APO DLL failed its integrity check (got $copiedHash)"
        }
    }
    & $icacls $target /inheritance:r /grant:r `
        "*S-1-5-18:F" "*S-1-5-32-544:F" "*S-1-5-19:RX" "*S-1-5-32-545:RX" | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to restrict the protected AudioFlow APO DLL"
    }
    # Cache the admin-protected endpoint manager for future elevated runs.
    if (-not [string]::IsNullOrWhiteSpace($PSCommandPath) -and
        (Test-Path -LiteralPath $PSCommandPath -PathType Leaf)) {
        try {
            $scriptTarget = Join-Path $ProtectedApoDir "endpoint-manager.ps1"
            if (-not [string]::Equals(
                    $PSCommandPath, $scriptTarget,
                    [StringComparison]::OrdinalIgnoreCase)) {
                Copy-Item -LiteralPath $PSCommandPath -Destination $scriptTarget -Force
                & $icacls $scriptTarget /inheritance:r /grant:r `
                    "*S-1-5-18:F" "*S-1-5-32-544:F" "*S-1-5-19:RX" "*S-1-5-32-545:RX" | Out-Null
            }
        } catch {
            Write-Warning "Could not cache the protected endpoint manager: $($_.Exception.Message)"
        }
    }
    return $target
}

function Assert-VcRuntimePresent {
    $system32 = Join-Path $env:SystemRoot "System32"
    $missingVcRuntime = @(
        @("VCRUNTIME140.dll", "VCRUNTIME140_1.dll", "MSVCP140.dll") |
            Where-Object {
                -not (Test-Path -LiteralPath (Join-Path $system32 $_))
            }
    )
    if ($missingVcRuntime.Count -gt 0) {
        $vcArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "ARM64" } else { "x64" }
        throw ("AudioFlow DSP requires the Microsoft Visual C++ 2015-2022 Redistributable ($vcArch). Missing: " +
            ($missingVcRuntime -join ", "))
    }
}
$SlotDefinitions = [ordered]@{
    LFX = @{
        Value = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1"
        Modes = ""
    }
    GFX = @{
        Value = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2"
        Modes = ""
    }
    SFX = @{
        Value = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5"
        Modes = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},5"
    }
    MFX = @{
        Value = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6"
        Modes = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6"
    }
    EFX = @{
        Value = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7"
        Modes = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7"
    }
}

function Test-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    return $principal.IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Restart-AudioGraph {
    # AudioEndpointBuilder caches the endpoint filter chain, so it has to be
    # restarted for FxProperties changes to take effect; then Windows Audio is
    # restarted to start a fresh audiodg. Delay before probing so the new
    # audio graph is ready.
    try {
        Restart-Service -Name AudioEndpointBuilder -Force -ErrorAction Stop
    } catch {
        Write-Warning "Audio endpoint refresh failed; reboot may be required: $($_.Exception.Message)"
    }
    try {
        Restart-Service -Name AudioSrv -Force -ErrorAction Stop
    } catch {
        Write-Warning "Windows Audio restart failed: $($_.Exception.Message)"
    }
    Start-Sleep -Milliseconds 1500
}

function Get-RegistryValueState {
    param(
        [Parameter(Mandatory)]
        [string]$Path,
        [Parameter(Mandatory)]
        [string]$Name
    )

    if (-not (Test-Path -LiteralPath $Path)) {
        return [pscustomobject]@{ Exists = $false; Value = $null }
    }
    $key = Get-Item -LiteralPath $Path
    if ($key.GetValueNames() -notcontains $Name) {
        return [pscustomobject]@{ Exists = $false; Value = $null }
    }
    return [pscustomobject]@{
        Exists = $true
        Value = Get-ItemPropertyValue -LiteralPath $Path -Name $Name
    }
}

function Ensure-RegistryKey {
    param(
        [Parameter(Mandatory)]
        [string]$Path
    )

    if (Test-Path -LiteralPath $Path) {
        return
    }
    # Never use `New-Item -Path <regkey> -Force` on registry paths: PowerShell's
    # registry provider deletes the existing subkey tree before recreating it,
    # which fails on protected Windows keys (e.g. CurrentVersion\Audio on Win10
    # 22H2) and wipes sibling subkeys under $BackupRoot.
    $subKeyPath = $Path -replace '^HKLM:\\', ''
    $created = [Microsoft.Win32.Registry]::LocalMachine.CreateSubKey($subKeyPath)
    if ($null -eq $created) {
        throw "Failed to create registry key $Path"
    }
    $created.Close()
}

function Enable-ProtectedAudioDgCompatibility {
    $state = Get-RegistryValueState -Path $ProtectedAudioDgKey `
        -Name "DisableProtectedAudioDG"
    if ($state.Exists -and [int]$state.Value -eq 1) {
        return $false
    }
    if (-not (Test-Path -LiteralPath $ProtectedAudioDgBackup)) {
        Ensure-RegistryKey -Path $ProtectedAudioDgBackup
        # Write the original value first and "OriginalPresent" last: the latter
        # is the completion marker, so a crash between the writes cannot look
        # like a complete backup without its value.
        if ($state.Exists) {
            New-ItemProperty -LiteralPath $ProtectedAudioDgBackup `
                -Name "OriginalValue" -PropertyType DWord `
                -Value ([int]$state.Value) -Force | Out-Null
        }
        New-ItemProperty -LiteralPath $ProtectedAudioDgBackup `
            -Name "OriginalPresent" -PropertyType DWord `
            -Value $(if ($state.Exists) { 1 } else { 0 }) -Force | Out-Null
    }
    Ensure-RegistryKey -Path $ProtectedAudioDgKey
    Set-RegistryValueExact -Path $ProtectedAudioDgKey `
        -Name "DisableProtectedAudioDG" -Value 1 -Kind DWord
    Write-Warning "AudioFlow DSP needs DisableProtectedAudioDG=1 while its APO is unsigned; the original value is backed up and restored on Restore/Uninstall."
    return $true
}

function Restore-ProtectedAudioDgCompatibility {
    if (-not (Test-Path -LiteralPath $ProtectedAudioDgBackup)) {
        return $false
    }
    $present = Get-RegistryValueState -Path $ProtectedAudioDgBackup `
        -Name "OriginalPresent"
    if (-not $present.Exists) {
        Write-Warning "ProtectedAudioDg backup is incomplete; keeping it and leaving the current DisableProtectedAudioDG value unchanged. Inspect $ProtectedAudioDgBackup before removing it manually."
        return $false
    }
    if ([int]$present.Value -eq 1) {
        $original = Get-RegistryValueState -Path $ProtectedAudioDgBackup `
            -Name "OriginalValue"
        if (-not $original.Exists) {
            Write-Warning "ProtectedAudioDg backup is missing its original value; keeping it and leaving the current DisableProtectedAudioDG value unchanged. Inspect $ProtectedAudioDgBackup before removing it manually."
            return $false
        }
        Ensure-RegistryKey -Path $ProtectedAudioDgKey
        Set-RegistryValueExact -Path $ProtectedAudioDgKey `
            -Name "DisableProtectedAudioDG" -Value ([int]$original.Value) `
            -Kind DWord
    } elseif (Test-Path -LiteralPath $ProtectedAudioDgKey) {
        $current = Get-RegistryValueState -Path $ProtectedAudioDgKey `
            -Name "DisableProtectedAudioDG"
        if ($current.Exists) {
            Remove-RegistryValueExact -Path $ProtectedAudioDgKey `
                -Name "DisableProtectedAudioDG"
        }
    }
    Remove-Item -LiteralPath $ProtectedAudioDgBackup -Recurse -Force
    Write-Host "Restored the original DisableProtectedAudioDG state"
    return $true
}

function Restore-ProtectedAudioDgIfUnused {
    $remaining = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot `
            -ErrorAction SilentlyContinue).Count
    } else {
        0
    }
    if ($remaining -ne 0) {
        return
    }
    $bound = @(Get-AudioFlowBoundEndpoints)
    if ($bound.Count -ne 0) {
        return
    }
    Restore-ProtectedAudioDgCompatibility | Out-Null
}

function Open-RegistryKey {
    param(
        [Parameter(Mandatory)]
        [string]$Path,
        [Parameter(Mandatory)]
        [Security.AccessControl.RegistryRights]$Rights
    )

    $subKeyPath = $Path -replace '^HKLM:\\', ''
    $permCheck = if ($Rights -eq [Security.AccessControl.RegistryRights]::ReadKey) {
        [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadSubTree
    } else {
        [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree
    }
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
        $subKeyPath,
        $permCheck,
        $Rights)
    if ($null -eq $key) {
        throw "Registry key not found: $Path"
    }
    return $key
}

function Set-RegistryValueExact {
    param(
        [Parameter(Mandatory)]
        [string]$Path,
        [Parameter(Mandatory)]
        [string]$Name,
        [AllowNull()]
        $Value,
        [Microsoft.Win32.RegistryValueKind]$Kind
    )

    $key = Open-RegistryKey -Path $Path `
        -Rights ([Security.AccessControl.RegistryRights]::SetValue)
    try {
        $key.SetValue($Name, $Value, $Kind)
    } finally {
        $key.Close()
    }
}

function Remove-RegistryValueExact {
    param(
        [Parameter(Mandatory)]
        [string]$Path,
        [Parameter(Mandatory)]
        [string]$Name
    )

    $key = Open-RegistryKey -Path $Path `
        -Rights ([Security.AccessControl.RegistryRights]::SetValue)
    try {
        $key.DeleteValue($Name, $false)
    } finally {
        $key.Close()
    }
}

function Grant-ServiceReadAccess {
    param([Parameter(Mandatory)][string]$Path)
    # audiodg runs as LOCAL SERVICE and loads the APO from the per-user install
    # directory, whose inherited ACL only covers the user/SYSTEM/Administrators.
    # Replacing the DLL during an update resets this, so grant it on every
    # install/repair, not just once.
    $icacls = Join-Path $env:SystemRoot "System32\icacls.exe"
    & $icacls $Path /grant '*S-1-5-19:(RX)' | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to grant the audio service read access to $Path (icacls exit $LASTEXITCODE)"
    }
}

function Invoke-RegServer {
    param(
        [Parameter(Mandatory)]
        [string]$Path,
        [switch]$Unregister
    )

    if (-not $Unregister) {
        Grant-ServiceReadAccess -Path $Path
    }
    $regsvr32 = Join-Path $env:SystemRoot "System32\regsvr32.exe"
    $arguments = if ($Unregister) {
        @("/s", "/u", $Path)
    } else {
        @("/s", $Path)
    }
    $process = Start-Process -FilePath $regsvr32 -ArgumentList $arguments `
        -Wait -PassThru -WindowStyle Hidden
    if ($process.ExitCode -ne 0) {
        throw "regsvr32 failed with exit code $($process.ExitCode)"
    }
}

function Get-RegisteredApoDllPath {
    $inprocRegistration = Join-Path "HKLM:\SOFTWARE\Classes\CLSID\$OurClsid" "InprocServer32"
    if (-not (Test-Path -LiteralPath $inprocRegistration)) {
        return $null
    }
    $key = Open-RegistryKey -Path $inprocRegistration `
        -Rights ([Security.AccessControl.RegistryRights]::ReadKey)
    try {
        return [string]$key.GetValue("")
    } finally {
        $key.Close()
    }
}

function Initialize-Diagnostics {
    $stateRoot = "HKLM:\SOFTWARE\AudioFlow\ApoProbe"
    Ensure-RegistryKey -Path $stateRoot
    Ensure-RegistryKey -Path $RuntimeDiagnosticsKey
    $localService = [Security.Principal.SecurityIdentifier]::new("S-1-5-19")
    $aclRights = [Security.AccessControl.RegistryRights]::ReadPermissions -bor
        [Security.AccessControl.RegistryRights]::ChangePermissions
    $diagnosticsKey = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
        "SOFTWARE\AudioFlow\ApoProbe\Runtime",
        [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
        $aclRights)
    try {
        $diagnosticsAcl = $diagnosticsKey.GetAccessControl()
        $diagnosticsRule = [Security.AccessControl.RegistryAccessRule]::new(
            $localService,
            [Security.AccessControl.RegistryRights]::SetValue,
            [Security.AccessControl.InheritanceFlags]::None,
            [Security.AccessControl.PropagationFlags]::None,
            [Security.AccessControl.AccessControlType]::Allow)
        $diagnosticsAcl.SetAccessRule($diagnosticsRule)
        $diagnosticsKey.SetAccessControl($diagnosticsAcl)
    } finally {
        $diagnosticsKey.Close()
    }
}

function Grant-BackupReadAccess {
    param([string]$BackupPath)

    $subKeyPath = $BackupPath -replace '^HKLM:\\', ''
    $aclRights = [Security.AccessControl.RegistryRights]::ReadPermissions -bor
        [Security.AccessControl.RegistryRights]::ChangePermissions
    $backupKey = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
        $subKeyPath,
        [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
        $aclRights)
    try {
        $backupAcl = $backupKey.GetAccessControl()
        $readRule = [Security.AccessControl.RegistryAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new("S-1-5-19"),
            [Security.AccessControl.RegistryRights]::ReadKey,
            [Security.AccessControl.InheritanceFlags]::None,
            [Security.AccessControl.PropagationFlags]::None,
            [Security.AccessControl.AccessControlType]::Allow)
        $backupAcl.SetAccessRule($readRule)
        $backupKey.SetAccessControl($backupAcl)
    } finally {
        $backupKey.Close()
    }
}

function Clear-EndpointRuntime {
    if (-not (Test-Path -LiteralPath $RuntimeDiagnosticsKey)) {
        return
    }
    $compact = $normalizedGuid -replace '[{}:-]', ''
    $key = Get-Item -LiteralPath $RuntimeDiagnosticsKey
    $names = $key.GetValueNames()
    foreach ($field in @("Heartbeat", "ChildOk", "Generation", "EngineReady", "LimiterGrMdb", "ProtocolVersion")) {
        $name = "Endpoint.$compact.$field"
        if ($names -contains $name) {
            Remove-ItemProperty -LiteralPath $RuntimeDiagnosticsKey `
                -Name $name
        }
    }
}

function Get-AudioFlowSlotNames {
    param([Parameter(Mandatory)][string]$FxPath)
    $names = @()
    foreach ($name in $SlotDefinitions.Keys) {
        $state = Get-RegistryValueState -Path $FxPath `
            -Name $SlotDefinitions[$name].Value
        if ($state.Exists -and [string]::Equals(
                [string]$state.Value,
                $OurClsid,
                [StringComparison]::OrdinalIgnoreCase)) {
            $names += $name
        }
    }
    return $names
}

function Remove-AudioFlowSlots {
    param([Parameter(Mandatory)][string]$FxPath)
    $removed = $false
    foreach ($name in @(Get-AudioFlowSlotNames -FxPath $FxPath)) {
        Remove-RegistryValueExact -Path $FxPath `
            -Name $SlotDefinitions[$name].Value
        $removed = $true
    }
    return $removed
}

function Get-AudioFlowBoundEndpoints {
    if (-not (Test-Path -LiteralPath $RenderRoot)) {
        return @()
    }
    $bound = @()
    foreach ($entry in @(Get-ChildItem -LiteralPath $RenderRoot `
                -ErrorAction SilentlyContinue)) {
        $endpointKey = Join-Path $RenderRoot $entry.PSChildName
        $fxPath = Join-Path $endpointKey "FxProperties"
        if (-not (Test-Path -LiteralPath $fxPath)) {
            continue
        }
        $slots = @(Get-AudioFlowSlotNames -FxPath $fxPath)
        if ($slots.Count -gt 0) {
            $bound += [pscustomobject]@{
                EndpointGuid = $entry.PSChildName
                FxPath = $fxPath
                SlotNames = $slots
            }
        }
    }
    return $bound
}

function Remove-AudioFlowSlotsVerified {
    param([Parameter(Mandatory)][string]$FxPath)
    if (-not (Test-Path -LiteralPath $FxPath)) {
        return $false
    }
    $removed = Remove-AudioFlowSlots -FxPath $FxPath
    $remaining = @(Get-AudioFlowSlotNames -FxPath $FxPath)
    if ($remaining.Count -gt 0) {
        throw ("Failed to remove AudioFlow APO slots (" +
            ($remaining -join ", ") + ") from $FxPath")
    }
    return $removed
}

function Remove-AllAudioFlowBindings {
    $removedEndpoints = @()
    $failures = @()
    foreach ($binding in @(Get-AudioFlowBoundEndpoints)) {
        try {
            if (Remove-AudioFlowSlotsVerified -FxPath $binding.FxPath) {
                $removedEndpoints += $binding.EndpointGuid
            }
        } catch {
            $failures += "$($binding.EndpointGuid): $($_.Exception.Message)"
        }
    }
    $remaining = @(Get-AudioFlowBoundEndpoints)
    if ($remaining.Count -gt 0) {
        $remainingIds = @($remaining |
            ForEach-Object { $_.EndpointGuid }) -join ", "
        $detail = if ($failures.Count -gt 0) {
            " ($($failures -join "; "))"
        } else {
            ""
        }
        throw "Failed to remove AudioFlow APO bindings from endpoints: $remainingIds$detail"
    }
    if ($failures.Count -gt 0) {
        Write-Warning ("AudioFlow binding cleanup reported errors but no bindings remain: " +
            ($failures -join "; "))
    }
    return $removedEndpoints
}

function Remove-EmptyAudioFlowRoots {
    foreach ($root in @(
            $BackupRoot,
            "HKLM:\SOFTWARE\AudioFlow\ApoProbe",
            "HKLM:\SOFTWARE\AudioFlow")) {
        if ((Test-Path -LiteralPath $root) -and
            @(Get-ChildItem -LiteralPath $root `
                -ErrorAction SilentlyContinue).Count -eq 0) {
            Remove-Item -LiteralPath $root -Force
        }
    }
}

function Invoke-EngineTeardownIfUnused {
    param([string]$FallbackDllPath = "")

    $remaining = @(Get-ChildItem -LiteralPath $BackupRoot `
        -ErrorAction SilentlyContinue)
    if ($remaining.Count -gt 0) {
        return
    }
    # A binding can outlive its backup (interrupted install, failed rollback).
    # Never unregister the CLSID while any endpoint still points at it.
    try {
        $removedBindings = @(Remove-AllAudioFlowBindings)
    } catch {
        throw ("Refusing to unregister the AudioFlow APO while endpoint bindings could not be removed: " +
            $_.Exception.Message)
    }
    if ($removedBindings.Count -gt 0) {
        Write-Host ("Removed orphan AudioFlow APO bindings from " +
            ($removedBindings -join ", "))
    }
    $comRegistration = "HKLM:\SOFTWARE\Classes\CLSID\$OurClsid"
    $engineRegistration =
        "HKLM:\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\$OurClsid"
    # Prefer the live registered DLL path over a potentially stale backup DllPath.
    $dllToUnregister = Get-RegisteredApoDllPath
    if ([string]::IsNullOrWhiteSpace($dllToUnregister)) {
        $dllToUnregister = $FallbackDllPath
    }
    $isRegistered = (Test-Path -LiteralPath $comRegistration) -or
        (Test-Path -LiteralPath $engineRegistration)
    if ($isRegistered) {
        if (-not [string]::IsNullOrWhiteSpace($dllToUnregister) -and
            (Test-Path -LiteralPath $dllToUnregister -PathType Leaf)) {
            Invoke-RegServer -Path $dllToUnregister -Unregister
        } else {
            foreach ($registration in @($comRegistration, $engineRegistration)) {
                if (Test-Path -LiteralPath $registration) {
                    Remove-Item -LiteralPath $registration -Recurse -Force
                }
            }
        }
    }
    Restore-ProtectedAudioDgCompatibility | Out-Null
    if (Test-Path -LiteralPath $RuntimeDiagnosticsKey) {
        Remove-Item -LiteralPath $RuntimeDiagnosticsKey -Recurse -Force
    }
    Remove-EmptyAudioFlowRoots
}

function Set-PendingVerification {
    param([string]$BackupPath)
    New-ItemProperty -LiteralPath $BackupPath -Name "PendingVerification" `
        -PropertyType DWord -Value 1 -Force | Out-Null
}

function Clear-PendingVerification {
    param([string]$BackupPath)
    if (Test-Path -LiteralPath $BackupPath) {
        Remove-ItemProperty -LiteralPath $BackupPath `
            -Name "PendingVerification" -ErrorAction SilentlyContinue
    }
}

# Prefer slots that already host a vendor APO (that is the endpoint's active
# processing chain). A fresh endpoint uses the modern default slots instead.
function Get-CandidateModes {
    $existing = @()
    foreach ($name in @("GFX", "SFX", "MFX", "LFX", "EFX")) {
        $state = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions[$name].Value
        if ($state.Exists -and
            -not [string]::IsNullOrWhiteSpace([string]$state.Value) -and
            -not [string]::Equals(
                [string]$state.Value,
                $OurClsid,
                [StringComparison]::OrdinalIgnoreCase)) {
            $existing += $name
        }
    }
    $combined = Get-RegistryValueState `
        -Path (Join-Path $endpointKey "Properties") `
        -Name "{b3f8fa53-0004-438e-9003-51a46e139bfc},41"
    $defaults = if ($combined.Exists) {
        @("SFX", "MFX")
    } else {
        @("MFX", "SFX")
    }
    $candidates = @($existing)
    foreach ($name in $defaults) {
        if ($candidates -notcontains $name) {
            $candidates += $name
        }
    }
    return $candidates
}

function Get-TargetSlotName {
    param([string]$RequestedMode)

    if ($RequestedMode -ne "Auto") {
        if (-not $SlotDefinitions.Contains($RequestedMode)) {
            throw "Unknown APO install mode: $RequestedMode"
        }
        return $RequestedMode
    }

    $combined = Get-RegistryValueState -Path (Join-Path $endpointKey "Properties") `
        -Name "{b3f8fa53-0004-438e-9003-51a46e139bfc},41"
    if ($combined.Exists) {
        if ($sfxState.Exists -or -not $mfxState.Exists) {
            return "SFX"
        }
        return "MFX"
    }
    if ($mfxState.Exists) { return "MFX" }
    if ($efxState.Exists) { return "EFX" }
    if ($sfxState.Exists) { return "SFX" }
    if ($gfxState.Exists) { return "GFX" }
    if ($lfxState.Exists) { return "LFX" }
    return "MFX"
}

function Remove-BackingEndpoint {
    param([string]$BackupPath, [string]$FxPath)

    $modeState = Get-RegistryValueState -Path $BackupPath -Name "InstallMode"
    $mode = if ($modeState.Exists) { [string]$modeState.Value } else { "MFX" }
    if (-not $SlotDefinitions.Contains($mode)) {
        throw "Backup contains an unknown install mode: $mode"
    }
    $slot = $SlotDefinitions[$mode]

    $presentState = Get-RegistryValueState `
        -Path $BackupPath -Name "OriginalPresent"
    if (-not $presentState.Exists) {
        $presentState = Get-RegistryValueState `
            -Path $BackupPath -Name "OriginalMfxPresent"
    }
    $originalState = Get-RegistryValueState `
        -Path $BackupPath -Name "OriginalClsid"
    if (-not $originalState.Exists) {
        $originalState = Get-RegistryValueState `
            -Path $BackupPath -Name "OriginalMfxClsid"
    }
    $originalPresent = $presentState.Exists -and [int]$presentState.Value -eq 1
    if ($originalPresent) {
        if (-not $originalState.Exists -or
            [string]::IsNullOrWhiteSpace([string]$originalState.Value)) {
            throw "Backup is incomplete: OriginalClsid is missing"
        }
        Set-RegistryValueExact -Path $FxPath -Name $slot.Value `
            -Value ([string]$originalState.Value) -Kind String
    } else {
        $current = Get-RegistryValueState -Path $FxPath -Name $slot.Value
        if ($current.Exists -and
            [string]::Equals(
                [string]$current.Value,
                $OurClsid,
                [StringComparison]::OrdinalIgnoreCase)) {
            Remove-RegistryValueExact -Path $FxPath -Name $slot.Value
        }
    }

    $addedModes = Get-RegistryValueState `
        -Path $BackupPath -Name "AddedProcessingModes"
    if ($addedModes.Exists -and [int]$addedModes.Value -eq 1 -and
        -not [string]::IsNullOrWhiteSpace($slot.Modes)) {
        $currentModes = Get-RegistryValueState -Path $FxPath -Name $slot.Modes
        if ($currentModes.Exists) {
            $modes = @($currentModes.Value)
            if ($modes.Count -eq 1 -and [string]::Equals(
                    [string]$modes[0],
                    $DefaultProcessingMode,
                    [StringComparison]::OrdinalIgnoreCase)) {
                Remove-RegistryValueExact -Path $FxPath -Name $slot.Modes
            } else {
                Write-Warning "Processing modes changed outside AudioFlow and were preserved."
            }
        }
    }
    if (Test-Path -LiteralPath $BackupPath) {
        Remove-Item -LiteralPath $BackupPath -Recurse -Force
    }
}

function Set-OriginalChildMode {
    param([string]$BackupPath, [string]$Preference)

    if ($Preference -eq "Keep") {
        return
    }
    $value = if ($Preference -eq "Enable") { 1 } else { 0 }
    New-ItemProperty -LiteralPath $BackupPath -Name "EnableOriginalChild" `
        -PropertyType DWord -Value $value -Force | Out-Null
}

function Bind-Endpoint {
    param(
        [string]$Mode,
        [string]$ResolvedDll,
        [bool]$UseOriginalChild,
        [string]$FxPath,
        [string]$BackupPath,
        [switch]$AllowOriginalWrap
    )

    if ($backupExists) {
        throw "An AudioFlow backup already exists for $normalizedGuid"
    }
    $states = @{
        LFX = $lfxState
        GFX = $gfxState
        SFX = $sfxState
        MFX = $mfxState
        EFX = $efxState
    }
    $slot = $SlotDefinitions[$Mode]
    $original = $states[$Mode]
    if ($original.Exists -and [string]::Equals(
            [string]$original.Value,
            $OurClsid,
            [StringComparison]::OrdinalIgnoreCase)) {
        # A failed verification can leave the value pointing at AudioFlow after
        # its backup was removed. Treat it as an orphan and rebind cleanly.
        $original = [pscustomobject]@{ Exists = $false; Value = $null }
    }
    if ($original.Exists -and -not $AllowOriginalWrap) {
        throw "Endpoint has an original $Mode APO and wrapping was not approved"
    }

    $modesState = if ([string]::IsNullOrWhiteSpace($slot.Modes)) {
        [pscustomobject]@{ Exists = $true; Value = $null }
    } else {
        Get-RegistryValueState -Path $FxPath -Name $slot.Modes
    }
    $comRegistration = "HKLM:\SOFTWARE\Classes\CLSID\$OurClsid"
    $engineRegistration =
        "HKLM:\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\$OurClsid"
    $registrationExisted = (Test-Path -LiteralPath $comRegistration) -or
        (Test-Path -LiteralPath $engineRegistration)
    $otherBackups = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot | Where-Object {
            $_.PSChildName -ne $normalizedGuid
        }).Count
    } else {
        0
    }

    Ensure-RegistryKey -Path $BackupRoot
    Ensure-RegistryKey -Path $BackupPath
    New-ItemProperty -LiteralPath $BackupPath -Name "ManagedVersion" `
        -PropertyType DWord -Value 2 -Force | Out-Null
    New-ItemProperty -LiteralPath $BackupPath -Name "InstallMode" `
        -PropertyType String -Value $Mode -Force | Out-Null
    New-ItemProperty -LiteralPath $BackupPath -Name "OriginalPresent" `
        -PropertyType DWord -Value $(if ($original.Exists) { 1 } else { 0 }) `
        -Force | Out-Null
    New-ItemProperty -LiteralPath $BackupPath -Name "EnableOriginalChild" `
        -PropertyType DWord -Value $(if ($UseOriginalChild) { 1 } else { 0 }) `
        -Force | Out-Null
    if ($original.Exists) {
        New-ItemProperty -LiteralPath $BackupPath -Name "OriginalClsid" `
            -PropertyType String -Value ([string]$original.Value) -Force | Out-Null
    }
    New-ItemProperty -LiteralPath $BackupPath -Name "AddedProcessingModes" `
        -PropertyType DWord -Value 0 -Force | Out-Null
    New-ItemProperty -LiteralPath $BackupPath -Name "DllPath" `
        -PropertyType String -Value $ResolvedDll -Force | Out-Null

    try {
        Grant-BackupReadAccess -BackupPath $BackupPath
        Initialize-Diagnostics
        Clear-EndpointRuntime
        Invoke-RegServer -Path $ResolvedDll
        if (-not [string]::IsNullOrWhiteSpace($slot.Modes) -and
            -not $modesState.Exists) {
            Set-RegistryValueExact -Path $FxPath -Name $slot.Modes `
                -Value @($DefaultProcessingMode) -Kind MultiString
            New-ItemProperty -LiteralPath $BackupPath `
                -Name "AddedProcessingModes" -PropertyType DWord -Value 1 `
                -Force | Out-Null
        }
        Set-RegistryValueExact -Path $FxPath -Name $slot.Value `
            -Value $OurClsid -Kind String
    } catch {
        try {
            Remove-BackingEndpoint -BackupPath $BackupPath -FxPath $FxPath
        } catch {
            Write-Warning "Automatic rollback failed: $($_.Exception.Message)"
        }
        if (-not $registrationExisted -and $otherBackups -eq 0 -and
            ((Test-Path -LiteralPath $comRegistration) -or
             (Test-Path -LiteralPath $engineRegistration))) {
            try {
                $remainingBindings = @(Get-AudioFlowBoundEndpoints)
                if ($remainingBindings.Count -eq 0) {
                    Invoke-RegServer -Path $ResolvedDll -Unregister
                } else {
                    $remainingIds = @($remainingBindings |
                        ForEach-Object { $_.EndpointGuid }) -join ", "
                    Write-Warning "Kept the AudioFlow APO registration because endpoint bindings remain: $remainingIds"
                }
            } catch {
                Write-Warning "DLL unregister failed: $($_.Exception.Message)"
            }
        }
        throw
    }
}

function Resolve-ProbePath {
    if (-not [string]::IsNullOrWhiteSpace($ProbePath)) {
        return (Resolve-Path -LiteralPath $ProbePath).Path
    }
    $packaged = Join-Path $PSScriptRoot "..\audioflow-apo-host.exe"
    if (Test-Path -LiteralPath $packaged -PathType Leaf) {
        return (Resolve-Path -LiteralPath $packaged).Path
    }
    $source = Join-Path $PSScriptRoot "..\..\target\dist\audioflow-apo-host.exe"
    if (Test-Path -LiteralPath $source -PathType Leaf) {
        return (Resolve-Path -LiteralPath $source).Path
    }
    return ""
}

function Test-EndpointActivation {
    param([string]$ResolvedProbe)

    if ([string]::IsNullOrWhiteSpace($ResolvedProbe)) {
        return $true
    }
    $endpointId = "{0.0.0.00000000}.$normalizedGuid"
    # Use System.Diagnostics.Process directly: Windows PowerShell 5.1's
    # Start-Process -PassThru with redirected streams can leave ExitCode null
    # after WaitForExit(ms), which made every probe look like a failure.
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ResolvedProbe
    $psi.Arguments = '--probe-endpoint "' + $endpointId + '"'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $process = New-Object System.Diagnostics.Process
    $process.StartInfo = $psi
    try {
        [void]$process.Start()
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            try { $process.Kill() } catch { }
            try { [void]$process.WaitForExit(5000) } catch { }
            Write-Host "APO probe timed out after 30 seconds"
            return $false
        }
        $stdout = $outTask.Result
        $stderr = $errTask.Result
        $exitCode = $process.ExitCode
    } finally {
        $process.Dispose()
    }
    $detail = (@($stdout, $stderr) |
        Where-Object { -not [string]::IsNullOrWhiteSpace($_) }) -join " "
    if ($exitCode -ne 0) {
        Write-Host ("APO probe failed (exit " + $exitCode + "): " +
            $detail.Trim())
        try {
            $loadedModules = @(Get-Process audiodg -ErrorAction SilentlyContinue |
                ForEach-Object { $_.Modules } |
                Where-Object { $_.ModuleName -like '*AudioFlow*' } |
                ForEach-Object { $_.ModuleName })
            Write-Host "audiodg AudioFlow modules: $($loadedModules -join ', ')"
        } catch {
            Write-Host "audiodg module inspection failed: $($_.Exception.Message)"
        }
        try {
            Write-Host ("FxProperties now: " +
                (Get-ItemProperty -LiteralPath $fxPath | Out-String).Trim())
        } catch { }
    }
    return $exitCode -eq 0
}

if ($Action -eq "List") {
    if (-not (Test-Path -LiteralPath $RenderRoot)) {
        throw "Windows render endpoint registry was not found"
    }
    Get-ChildItem -LiteralPath $RenderRoot | ForEach-Object {
        $properties = Join-Path $_.PSPath "Properties"
        $state = Get-RegistryValueState -Path $_.PSPath -Name "DeviceState"
        $deviceName = Get-RegistryValueState `
            -Path $properties -Name "{b3f8fa53-0004-438e-9003-51a46e139bfc},6"
        $connectionName = Get-RegistryValueState `
            -Path $properties -Name "{a45c254e-df1c-4efd-8020-67d146a850e0},2"
        [pscustomobject]@{
            EndpointGuid = $_.PSChildName
            Name = if ($connectionName.Exists) {
                $connectionName.Value
            } elseif ($deviceName.Exists) {
                $deviceName.Value
            } else {
                "(unnamed)"
            }
            State = if ($state.Exists) { $state.Value } else { 0 }
        }
    } | Format-Table -AutoSize
    return
}

if ($Action -eq "RestoreAll") {
    if (-not [Environment]::Is64BitProcess) {
        throw "Run this script from 64-bit PowerShell"
    }
    $backupCount = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot -ErrorAction SilentlyContinue).Count
    } else {
        0
    }
    $boundEndpoints = @()
    $bindingProbeFailed = $false
    try {
        $boundEndpoints = @(Get-AudioFlowBoundEndpoints)
    } catch {
        $bindingProbeFailed = $true
    }
    $hasProtectedAudioDgBackup = Test-Path -LiteralPath $ProtectedAudioDgBackup
    $hasRegistration = (Test-Path -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$OurClsid") -or
        (Test-Path -LiteralPath "HKLM:\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\$OurClsid")
    if (-not (Test-Administrator)) {
        if ($backupCount -eq 0 -and -not $bindingProbeFailed -and
            $boundEndpoints.Count -eq 0 -and -not $hasProtectedAudioDgBackup -and
            -not $hasRegistration) {
            return
        }
        $powershell = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
        $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Action RestoreAll"
        if ($RestartAudio) {
            $arguments += " -RestartAudio"
        }
        $process = Start-Process -FilePath $powershell -Verb RunAs `
            -ArgumentList $arguments -WindowStyle Hidden -PassThru
        if ($null -eq $process) {
            throw "Failed to start the elevated AudioFlow restore"
        }
        if (-not $process.WaitForExit(120000)) {
            try { $process.Kill() } catch { }
            throw "Timed out waiting for the elevated AudioFlow restore"
        }
        exit $process.ExitCode
    }
    $restoredAny = $false
    if (Test-Path -LiteralPath $BackupRoot) {
        $restoreFailures = @()
        foreach ($entry in @(Get-ChildItem -LiteralPath $BackupRoot)) {
            try {
                & $PSCommandPath -Action Restore -EndpointGuid $entry.PSChildName -Force
                $restoredAny = $true
            } catch {
                $restoreFailures += "$($entry.PSChildName): $($_.Exception.Message)"
            }
        }
        if ($restoreFailures.Count -gt 0) {
            throw ("Failed to restore some AudioFlow endpoints: " + ($restoreFailures -join "; "))
        }
    }
    try {
        $removedBindings = @(Remove-AllAudioFlowBindings)
    } catch {
        throw ("Failed to clean up orphan AudioFlow APO bindings: " +
            $_.Exception.Message)
    }
    if ($removedBindings.Count -gt 0) {
        Write-Host ("Removed orphan AudioFlow APO bindings from " +
            ($removedBindings -join ", "))
    }
    $remainingBackups = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot -ErrorAction SilentlyContinue).Count
    } else {
        0
    }
    $remainingBindings = @(Get-AudioFlowBoundEndpoints)
    if ($remainingBackups -eq 0 -and $remainingBindings.Count -eq 0) {
        Invoke-EngineTeardownIfUnused
    }
    if ($RestartAudio -and ($restoredAny -or $removedBindings.Count -gt 0)) {
        Restart-AudioGraph
    }
    return
}

if ($Action -eq "UninstallEngine") {
    if (-not [Environment]::Is64BitProcess) {
        throw "Run this script from 64-bit PowerShell"
    }
    if (-not (Test-Administrator)) {
        throw "UninstallEngine requires an elevated 64-bit PowerShell process"
    }
    $backups = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot -ErrorAction SilentlyContinue)
    } else {
        @()
    }
    # "Uninstall engine" means removing it from every endpoint, matching the
    # confirmation shown in the app. Restore each endpoint first so the user
    # never has to unbind devices one by one; never unregister COM while an
    # endpoint still points at AudioFlow.
    $restoreFailures = @()
    foreach ($entry in $backups) {
        try {
            & $PSCommandPath -Action Restore -EndpointGuid $entry.PSChildName -Force
        } catch {
            $restoreFailures += "$($entry.PSChildName): $($_.Exception.Message)"
        }
    }
    if ($restoreFailures.Count -gt 0) {
        throw ("Refusing to remove the AudioFlow DSP engine while endpoints could not be restored: " +
            ($restoreFailures -join "; "))
    }
    try {
        $removedBindings = @(Remove-AllAudioFlowBindings)
    } catch {
        throw ("Refusing to remove the AudioFlow DSP engine while endpoint bindings could not be removed: " +
            $_.Exception.Message)
    }
    if ($removedBindings.Count -gt 0) {
        Write-Host ("Removed orphan AudioFlow APO bindings from " +
            ($removedBindings -join ", "))
    }

    $comRegistration = "HKLM:\SOFTWARE\Classes\CLSID\$OurClsid"
    $engineRegistration =
        "HKLM:\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\$OurClsid"
    $dllPath = Get-RegisteredApoDllPath
    if (-not [string]::IsNullOrWhiteSpace($dllPath) -and
        (Test-Path -LiteralPath $dllPath -PathType Leaf)) {
        Invoke-RegServer -Path $dllPath -Unregister
    } else {
        foreach ($registration in @($comRegistration, $engineRegistration)) {
            if (Test-Path -LiteralPath $registration) {
                Remove-Item -LiteralPath $registration -Recurse -Force
            }
        }
    }
    Restore-ProtectedAudioDgCompatibility | Out-Null
    $protectedState = Get-RegistryValueState -Path $ProtectedAudioDgKey `
        -Name "DisableProtectedAudioDG"
    if ($protectedState.Exists -and [int]$protectedState.Value -eq 1 -and
        -not (Test-Path -LiteralPath $ProtectedAudioDgBackup)) {
        Write-Warning "DisableProtectedAudioDG=1 was not set by this AudioFlow version and was left unchanged. Remove it manually if you do not need it."
    }
    if (Test-Path -LiteralPath $RuntimeDiagnosticsKey) {
        Remove-Item -LiteralPath $RuntimeDiagnosticsKey -Recurse -Force
    }
    Remove-EmptyAudioFlowRoots
    Write-Host "Uninstalled the AudioFlow DSP engine"
    if ($RestartAudio) {
        Restart-AudioGraph
    }
    return
}

if ($Action -eq "RefreshEngine") {
    if (-not [Environment]::Is64BitProcess) {
        throw "Run this script from 64-bit PowerShell"
    }
    if (-not (Test-Administrator)) {
        throw "RefreshEngine requires an elevated 64-bit PowerShell process"
    }
    $hasBackups = if (Test-Path -LiteralPath $BackupRoot) {
        @(Get-ChildItem -LiteralPath $BackupRoot -ErrorAction SilentlyContinue).Count -gt 0
    } else {
        $false
    }
    $hasBindings = @(Get-AudioFlowBoundEndpoints).Count -gt 0
    if (-not ($hasBackups -or $hasBindings)) {
        Write-Host "No active AudioFlow endpoint backups or bindings; nothing to refresh"
        return
    }
    if ([string]::IsNullOrWhiteSpace($DllPath)) {
        throw "-DllPath is required for RefreshEngine"
    }
    if ($ExpectedDllSha256 -notmatch '^[0-9a-fA-F]{64}$') {
        throw "An expected SHA-256 digest is required to refresh the AudioFlow APO DLL"
    }
    if (-not (Test-Path -LiteralPath $DllPath -PathType Leaf)) {
        throw "APO DLL not found: $DllPath"
    }
    $currentRegistered = Get-RegisteredApoDllPath
    if (-not [string]::IsNullOrWhiteSpace($currentRegistered) -and
        (Test-Path -LiteralPath $currentRegistered -PathType Leaf)) {
        $currentHash = (Get-FileHash -LiteralPath $currentRegistered -Algorithm SHA256).Hash
        if ([string]::Equals($currentHash, $ExpectedDllSha256, [StringComparison]::OrdinalIgnoreCase)) {
            Write-Host "AudioFlow DSP engine registration already matches $ExpectedDllSha256"
            return
        }
    }
    $resolvedSource = (Resolve-Path -LiteralPath $DllPath).Path
    Assert-VcRuntimePresent
    $resolvedDll = Install-ProtectedApoDll -SourcePath $resolvedSource `
        -ExpectedSha256 $ExpectedDllSha256
    Invoke-RegServer -Path $resolvedDll
    $registeredDll = Get-RegisteredApoDllPath
    if ([string]::IsNullOrWhiteSpace($registeredDll) -or
        -not [string]::Equals(
            $registeredDll,
            $resolvedDll,
            [StringComparison]::OrdinalIgnoreCase)) {
        throw ("The AudioFlow APO registration does not point to the refreshed DLL (got '$registeredDll', expected '$resolvedDll')")
    }
    if (-not (Test-Path -LiteralPath $registeredDll -PathType Leaf)) {
        throw "The registered AudioFlow APO DLL was not found after refresh: $registeredDll"
    }
    $registeredHash = (Get-FileHash -LiteralPath $registeredDll -Algorithm SHA256).Hash
    if (-not [string]::Equals(
            $registeredHash,
            $ExpectedDllSha256,
            [StringComparison]::OrdinalIgnoreCase)) {
        throw ("The registered AudioFlow APO DLL failed its integrity check after refresh (got $registeredHash)")
    }
    if (Test-Path -LiteralPath $BackupRoot) {
        foreach ($entry in @(Get-ChildItem -LiteralPath $BackupRoot -ErrorAction SilentlyContinue)) {
            Set-ItemProperty -LiteralPath $entry.PSPath -Name "DllPath" -Value $resolvedDll -ErrorAction SilentlyContinue
        }
    }
    if ($RestartAudio) {
        Restart-AudioGraph
    }
    Write-Host "Refreshed the AudioFlow DSP engine registration to $resolvedDll"
    return
}

if ([string]::IsNullOrWhiteSpace($EndpointGuid)) {
    throw "-EndpointGuid is required for $Action"
}
if (-not [Environment]::Is64BitProcess) {
    throw "Run this script from 64-bit PowerShell"
}

$normalizedGuid = [Guid]::Parse($EndpointGuid).ToString("B").ToLowerInvariant()
$endpointKey = Join-Path $RenderRoot $normalizedGuid
$fxPath = Join-Path $endpointKey "FxProperties"
$backupPath = Join-Path $BackupRoot $normalizedGuid
if (-not (Test-Path -LiteralPath $endpointKey)) {
    if ($Action -eq "Restore" -and (Test-Path -LiteralPath $backupPath)) {
        # The endpoint was removed (device uninstalled from Windows) while a
        # backup remained. There is nothing to restore, but the stale backup
        # must not block RestoreAll/uninstall forever.
        $dllState = Get-RegistryValueState -Path $backupPath -Name "DllPath"
        Remove-Item -LiteralPath $backupPath -Recurse -Force
        Clear-EndpointRuntime
        Invoke-EngineTeardownIfUnused -FallbackDllPath $(if ($dllState.Exists) { [string]$dllState.Value } else { "" })
        Write-Host "Dropped the backup for removed endpoint $normalizedGuid"
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        return
    }
    throw "Render endpoint not found: $normalizedGuid"
}
$backupExists = Test-Path -LiteralPath $backupPath
$lfxState = Get-RegistryValueState -Path $fxPath `
    -Name $SlotDefinitions.LFX.Value
$gfxState = Get-RegistryValueState -Path $fxPath `
    -Name $SlotDefinitions.GFX.Value
$sfxState = Get-RegistryValueState -Path $fxPath `
    -Name $SlotDefinitions.SFX.Value
$mfxState = Get-RegistryValueState -Path $fxPath `
    -Name $SlotDefinitions.MFX.Value
$efxState = Get-RegistryValueState -Path $fxPath `
    -Name $SlotDefinitions.EFX.Value

if ($Action -eq "Status") {
    $isAudioFlowStatus = @(Get-AudioFlowSlotNames -FxPath $fxPath).Count -gt 0
    $managedVersion = if ($backupExists) {
        Get-RegistryValueState -Path $backupPath -Name "ManagedVersion"
    } else {
        [pscustomobject]@{ Exists = $false; Value = $null }
    }
    if ($managedVersion.Exists -and [int]$managedVersion.Value -gt 2) {
        throw "This endpoint was configured by a newer AudioFlow version"
    }
    [pscustomobject]@{
        EndpointGuid = $normalizedGuid
        Managed = $backupExists
        IsAudioFlow = $isAudioFlowStatus
        ManagedVersion = if ($managedVersion.Exists) {
            $managedVersion.Value
        } else {
            "(none)"
        }
        BackupPath = if ($backupExists) { $backupPath } else { "(none)" }
    } | Format-List
    return
}

if (-not (Test-Administrator)) {
    throw "Install and Restore require an elevated 64-bit PowerShell process"
}

if ($Action -eq "Install" -or $Action -eq "InstallBest") {
    if ([string]::IsNullOrWhiteSpace($DllPath)) {
        $DllPath = Join-Path $PSScriptRoot `
            "build\AudioFlowApoProbe-pass-through.dll"
    }
    $resolvedDll = (Resolve-Path -LiteralPath $DllPath).Path
    if (-not (Test-Path -LiteralPath $resolvedDll -PathType Leaf)) {
        throw "APO DLL not found: $resolvedDll"
    }
    Assert-VcRuntimePresent
    $resolvedProbe = Resolve-ProbePath
    $resolvedDll = Install-ProtectedApoDll `
        -SourcePath $resolvedDll -ExpectedSha256 $ExpectedDllSha256
    $rebootRequired = Enable-ProtectedAudioDgCompatibility
    if (-not $backupExists -and (Remove-AudioFlowSlotsVerified -FxPath $fxPath)) {
        Write-Host "Removed orphan AudioFlow APO binding before install"
    }
    if ($backupExists) {
        $managedVersion = Get-RegistryValueState `
            -Path $backupPath -Name "ManagedVersion"
        if ($managedVersion.Exists -and [int]$managedVersion.Value -gt 2) {
            throw "This endpoint was configured by a newer AudioFlow version"
        }
        $currentMode = Get-RegistryValueState `
            -Path $backupPath -Name "InstallMode"
        $mode = if ($currentMode.Exists) {
            [string]$currentMode.Value
        } else {
            "MFX"
        }
        if (-not $SlotDefinitions.Contains($mode)) {
            throw "Backup contains an unknown install mode: $mode"
        }
        $current = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions[$mode].Value
        if (-not $current.Exists -or -not [string]::Equals(
                [string]$current.Value,
                $OurClsid,
                [StringComparison]::OrdinalIgnoreCase)) {
            throw "This endpoint has an AudioFlow backup but is no longer bound"
        }
        Invoke-RegServer -Path $resolvedDll
        Initialize-Diagnostics
        Clear-EndpointRuntime
        New-ItemProperty -LiteralPath $backupPath -Name "DllPath" `
            -PropertyType String -Value $resolvedDll -Force | Out-Null
        Set-OriginalChildMode -BackupPath $backupPath `
            -Preference $SetOriginalChild
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        if (Test-EndpointActivation -ResolvedProbe $resolvedProbe) {
            Clear-PendingVerification -BackupPath $backupPath
            Write-Host "AudioFlow DSP is active on $normalizedGuid"
            return
        }
        if ($rebootRequired) {
            Set-PendingVerification -BackupPath $backupPath
            Write-Host "AudioFlow DSP is bound. Restart Windows to finish setup."
            exit 3010
        }
        if ($Action -ne "InstallBest") {
            throw "The existing AudioFlow binding did not initialize"
        }
        Remove-BackingEndpoint -BackupPath $backupPath -FxPath $fxPath
        $backupExists = $false
        $lfxState = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions.LFX.Value
        $gfxState = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions.GFX.Value
        $sfxState = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions.SFX.Value
        $mfxState = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions.MFX.Value
        $efxState = Get-RegistryValueState -Path $fxPath `
            -Name $SlotDefinitions.EFX.Value
    }

    if ($Action -eq "Install") {
        $mode = Get-TargetSlotName -RequestedMode $InstallMode
        $useOriginal = $SetOriginalChild -ne "Disable"
        Bind-Endpoint -Mode $mode -ResolvedDll $resolvedDll `
            -UseOriginalChild $useOriginal -FxPath $fxPath `
            -BackupPath $backupPath
        $backupExists = $true
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        if (Test-EndpointActivation -ResolvedProbe $resolvedProbe) {
            Clear-PendingVerification -BackupPath $backupPath
            Write-Host "Bound and verified AudioFlow DSP in $mode on $normalizedGuid"
            return
        }
        if ($rebootRequired) {
            Set-PendingVerification -BackupPath $backupPath
            Write-Host "AudioFlow DSP is bound. Restart Windows to finish setup."
            exit 3010
        }
        Remove-BackingEndpoint -BackupPath $backupPath -FxPath $fxPath
        Clear-EndpointRuntime
        Restore-ProtectedAudioDgIfUnused
        throw "AudioFlow DSP was rolled back because $mode did not initialize"
    }

    if ($rebootRequired) {
        # The compatibility switch only takes effect for some systems after a
        # reboot, so activation cannot be proven yet. Bind the first usable
        # slot, try once, and leave a pending marker for post-reboot completion.
        $chosen = $null
        foreach ($candidate in (Get-CandidateModes)) {
            try {
                Bind-Endpoint -Mode $candidate -ResolvedDll $resolvedDll `
                    -UseOriginalChild ($SetOriginalChild -ne "Disable") `
                    -FxPath $fxPath -BackupPath $backupPath `
                    -AllowOriginalWrap:$AllowOriginalWrap
                $chosen = $candidate
                break
            } catch {
                Write-Host "Skipping $candidate`: $($_.Exception.Message)"
            }
        }
        if (-not $chosen) {
            throw "No AudioFlow APO slot could be bound on this endpoint"
        }
        $backupExists = $true
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        if (Test-EndpointActivation -ResolvedProbe $resolvedProbe) {
            Clear-PendingVerification -BackupPath $backupPath
            Write-Host "Verified AudioFlow DSP in $chosen on $normalizedGuid"
            return
        }
        Set-PendingVerification -BackupPath $backupPath
        Write-Host "AudioFlow DSP is bound in $chosen. Restart Windows to finish setup."
        exit 3010
    }

    # Each failed candidate reloads the audio graph, so walk the likely slots
    # in order and stop at the first one Windows actually loads.
    $modes = @(Get-CandidateModes)
    Write-Host ("Install candidates: " + ($modes -join ",") +
        " | AllowOriginalWrap=" + $AllowOriginalWrap +
        " | rebootRequired=" + $rebootRequired)
    $verified = $false
    foreach ($candidate in $modes) {
        Write-Host "Trying APO slot: $candidate"
        try {
            Bind-Endpoint -Mode $candidate -ResolvedDll $resolvedDll `
                -UseOriginalChild ($SetOriginalChild -ne "Disable") `
                -FxPath $fxPath -BackupPath $backupPath `
                -AllowOriginalWrap:$AllowOriginalWrap
        } catch {
            # A slot that already holds another vendor APO and was not approved
            # for wrapping must not abort the remaining candidates.
            Write-Host ("Skipping " + $candidate + ": " + $_.Exception.Message)
            continue
        }
        Write-Host ("Bound slot " + $candidate + "; probing...")
        $backupExists = $true
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        $probeOk = Test-EndpointActivation -ResolvedProbe $resolvedProbe
        Write-Host ("Probe result for " + $candidate + ": " + $probeOk)
        if ($probeOk) {
            $verified = $true
            Clear-PendingVerification -BackupPath $backupPath
            Write-Host "Verified AudioFlow DSP in $candidate on $normalizedGuid"
            break
        }
        Remove-BackingEndpoint -BackupPath $backupPath -FxPath $fxPath
        $backupExists = $false
    }
    if (-not $verified) {
        Clear-EndpointRuntime
        Restore-ProtectedAudioDgIfUnused
        throw "No verified APO installation mode worked; the endpoint was restored"
    }
    return
}

if ($Action -eq "Restore") {
    if (-not $backupExists) {
        # The binding can outlive its backup if an install was interrupted
        # between writing FxProperties and persisting the backup.
        if (-not (Remove-AudioFlowSlotsVerified -FxPath $fxPath)) {
            throw "No AudioFlow backup exists for endpoint $normalizedGuid"
        }
        Clear-EndpointRuntime
        Invoke-EngineTeardownIfUnused
        Write-Host "Removed orphan AudioFlow binding from $normalizedGuid"
        if ($RestartAudio) {
            Restart-AudioGraph
        }
        return
    }
    $managedVersion = Get-RegistryValueState `
        -Path $backupPath -Name "ManagedVersion"
    if ($managedVersion.Exists -and [int]$managedVersion.Value -gt 2 -and -not $Force) {
        throw "This endpoint was configured by a newer AudioFlow version"
    }
    $currentMode = Get-RegistryValueState `
        -Path $backupPath -Name "InstallMode"
    $mode = if ($currentMode.Exists) { [string]$currentMode.Value } else { "MFX" }
    if (-not $SlotDefinitions.Contains($mode)) {
        throw "Backup contains an unknown install mode: $mode"
    }
    $currentState = Get-RegistryValueState -Path $fxPath `
        -Name $SlotDefinitions[$mode].Value
    $isAudioFlow = $currentState.Exists -and [string]::Equals(
        [string]$currentState.Value,
        $OurClsid,
        [StringComparison]::OrdinalIgnoreCase)
    if (-not $isAudioFlow -and -not $Force) {
        throw "The endpoint was changed by another tool; inspect it before forcing restore"
    }

    $dllState = Get-RegistryValueState -Path $backupPath -Name "DllPath"
    Remove-BackingEndpoint -BackupPath $backupPath -FxPath $fxPath
    Remove-AudioFlowSlotsVerified -FxPath $fxPath | Out-Null
    Clear-EndpointRuntime
    Invoke-EngineTeardownIfUnused -FallbackDllPath $(if ($dllState.Exists) { [string]$dllState.Value } else { "" })
    Write-Host "Restored endpoint $normalizedGuid"
    if ($RestartAudio) {
        Restart-AudioGraph
    }
    return
}
