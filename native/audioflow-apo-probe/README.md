# AudioFlow APO probe

This directory contains the native AudioFlow APO implementation and its
low-level verification tools.

The DLL exposes one Windows Audio Processing Object and forwards its real-time
audio blocks to the Rust `audioflow-dsp` core through a small C ABI. The default
build is a bit-exact pass-through. `-ProbeGainDb 6` adds one 1 kHz peaking
filter so load, format negotiation and audible processing can be checked on a
test machine.

Build without changing any system configuration:

```powershell
.\native\audioflow-apo-probe\build.ps1
.\native\audioflow-apo-probe\build.ps1 -ProbeGainDb 6
```

The builds are kept separate as `AudioFlowApoProbe-pass-through.dll` and
`AudioFlowApoProbe-peaking-1khz-plus6db.dll`.

Building and running the native smoke test does not register the CLSID or edit
endpoint properties. The endpoint manager is the only native tool that writes
those values. It backs up the original APO registration and removes its own
registration on `Restore`.

`endpoint-manager.ps1` is an explicit stage-0 test tool. It lists endpoints and
only changes the one GUID supplied by the user:

```powershell
.\native\audioflow-apo-probe\endpoint-manager.ps1 -Action List
.\native\audioflow-apo-probe\endpoint-manager.ps1 -Action Status -EndpointGuid "{endpoint-guid}"
.\native\audioflow-apo-probe\endpoint-manager.ps1 -Action Install -EndpointGuid "{endpoint-guid}"
.\native\audioflow-apo-probe\endpoint-manager.ps1 -Action Restore -EndpointGuid "{endpoint-guid}"
```

Run `Install`, `InstallBest` and `Restore` from elevated 64-bit PowerShell.
The manager supports LFX, GFX, SFX, MFX and EFX slots. `InstallBest` binds a
candidate, activates the exact endpoint through WASAPI, accepts it only after
the APO writes a fresh heartbeat, and restores the original registry values
before trying the next mode. If a vendor child APO is the only failure it
retries with that child disabled, which is recorded in the endpoint backup.

The wrapper changes the initialization structure's CLSID back to the original
APO CLSID before calling the child APO. The probe records non-real-time
initialization and lock milestones in
`HKLM\SOFTWARE\AudioFlow\ApoProbe\Runtime`; this diagnostic key is removed by
`Restore`.

Stage-0 host results on Windows 11 build 26100 with a Misiom-Aries Pro USB
endpoint whose driver uses an OHUB legacy GFX APO:

- The Rust DSP tests cover 44.1/48/96/192 kHz; this USB endpoint itself exposes
  only 48 kHz, 24-bit.
- The native pass-through build measured 0.000 dB.
- The probe build measured 6.000 dB in the native processing harness and moved
  host loopback from -30.00 dB to -24.00 dB.
- The original `ohub_apo.dll` and the AudioFlow DLL were loaded together;
  child creation, initialization and lock all returned `S_OK`.
- Five consecutive independent playback sessions stayed at -24.00 dB without
  an `audiodg` restart or crash.
- `Restore` returned the endpoint to the original OHUB CLSID, removed the
  global APO registration and restored the -30.00 dB baseline.
- No `DisableProtectedAudioDG` value was present for the successful ATL run.

The Realtek S/PDIF endpoint was also tested through the modern MFX path. Its
driver-protected `FxProperties` key only grants `SetValue`, so the manager uses
the exact registry right instead of requesting a writable registry provider
handle. The original Windows `WMALFXGFXDSP.dll` remained in the chain:

- Both `WMALFXGFXDSP.dll` and the AudioFlow DLL were loaded together.
- The original MFX child created, initialized and locked successfully.
- Host loopback changed from -30.00 dB to -24.00 dB.
- `Restore` returned the endpoint to its original MFX CLSID and default output
  was switched back to the USB endpoint.

Still required for release distribution: production signing, endpoint backup
rotation, driver updates, sleep/wake, rapid parameter changes, Bluetooth, HDMI, multi-channel and broader OEM APO coverage.
rotation, driver updates, sleep/wake, rapid parameter changes, Bluetooth, HDMI,
multi-channel and broader OEM APO coverage.

## Dynamic configuration protocol

`crates/audioflow-apo-protocol` defines the fixed 2088-byte snapshot used across
the interactive user session and the LocalService audio graph:

- Path:
  `C:\Users\Public\Documents\AudioFlow\Apo\snapshots\<32 lowercase endpoint hex>.bin`.
- Payload: protocol magic/version, generation, global gain, enabled/dual flags
  and up to 32 left plus 32 right bands. Disabled trailing slots preserve the
  user-selected band count without changing the fixed ABI.
- Synchronization: the host writes a complete versioned snapshot to a unique
  temporary file and atomically replaces the destination. The APO watches the
  directory and only opens complete snapshots.
- Session boundary: the previous `Local\...` named mapping was removed because
  `audiodg` runs as LocalService in a different session namespace and could
  not see user-session mappings. The public snapshot also works without
  granting the audio service broad object-namespace permissions.

AudioFlow publishes committed settings and live-preview snapshots into the
files. The APO reads a valid snapshot during `LockForProcess`, then reloads
after directory notifications. With no valid snapshot it remains a bit-exact
pass-through.

The APO control worker prepares a new processor off the audio thread, swaps it
at a block boundary and crossfades the old/new results over 15 ms. Retired
processors are reaped by the control thread outside the real-time path.

## Persistent per-user host

`crates/audioflow-apo-host` is a lightweight per-user background process. It
reads committed and preview snapshots from:

```text
C:\Users\Public\Documents\AudioFlow\Apo\profiles.json
C:\Users\Public\Documents\AudioFlow\Apo\live.json
```

The host owns the atomic snapshot files after the settings process exits.
`profiles.json` is the committed fallback; `live.json` carries slider updates
without changing the committed store. When preview data is removed or becomes
unreadable, the host republishes the committed profile.

Install a current-user `Run` entry and start the single-instance host:

```powershell
audioflow-apo-host.exe --install-startup
```

Remove the startup entry and stop the running host:

```powershell
audioflow-apo-host.exe --uninstall-startup
```

The host is per-user because configuration belongs to the signed-in user,
while the file format and audio-service reader no longer depend on that
session. It uses directory notifications instead of continuous polling.
