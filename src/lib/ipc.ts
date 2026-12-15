import { invoke } from '@tauri-apps/api/core';
import { isChineseLang, type Lang } from '../i18n';
import type {
  AppDiagnostics,
  AppSettings,
  AudioFormat,
  AutoEqImportResult,
  AutoEqIndexEntry,
  AutoEqSyncResult,
  ConfigBackup,
  CurveOverlayData,
  DacFilter,
  DacWorkMode,
  DeviceImageResult,
  EqFitResult,
  FileGrantPurpose,
  GainMode,
  HardwareState,
  PeqBand,
  PickedFileGrant,
  ProfileApplyResult,
  SceneProfile,
  SoftEqEngineStatus,
  UnifiedDevice,
  UpdateCheckResult,
} from '../types';

export interface HardwareControlsPatchArgs {
  gainMode: GainMode | null;
  dacWorkMode: DacWorkMode | null;
  dacFilter: DacFilter | null;
  dacBalance: number | null;
  micGainDb: number | null;
  ledEnabled: boolean | null;
  dreEnabled: boolean | null;
  depopEnabled: boolean | null;
  extraValues: Record<string, number>;
}

/**
 * Categorizes raw Rust/Win32 error strings into user-friendly localized messages
 * while preserving the concise technical detail for diagnostics.
 */
export function formatUserError(err: unknown, lang: Lang): string {
  const raw = err instanceof Error ? err.message : String(err);
  const lower = raw.toLowerCase();
  const isEn = !isChineseLang(lang);

  if (lower.includes('sha-256') || lower.includes('sha256sums') || lower.includes('trusted')) {
    return isEn
      ? `Security verification failed: ${raw}`
      : `安全校验未通过：${raw}`;
  }
  if (lower.includes('busy') || lower.includes('already in progress') || lower.includes('sharing violation')) {
    return isEn
      ? `Device or task is busy, please retry (${raw})`
      : `设备或任务正忙，请稍后重试（${raw}）`;
  }
  if (
    lower.includes('not found') ||
    lower.includes('disconnected') ||
    lower.includes('no such device') ||
    lower.includes('failed to open hid')
  ) {
    return isEn
      ? `Device unreachable or disconnected (${raw})`
      : `设备未连接或无法访问（${raw}）`;
  }
  if (lower.includes('timed out') || lower.includes('timeout')) {
    return isEn
      ? `Device communication timed out (${raw})`
      : `设备通信超时，请检查连接后重试（${raw}）`;
  }
  if (lower.includes('unsupported') || lower.includes('not supported')) {
    return isEn
      ? `Operation not supported on this device (${raw})`
      : `当前设备不支持该操作（${raw}）`;
  }
  return raw;
}

/** Strictly typed IPC boundary for every Tauri backend command. */
export const ipc = {
  listDevices: () => invoke<UnifiedDevice[]>('list_devices'),
  refreshDevices: () => invoke<UnifiedDevice[]>('refresh_devices'),
  selectDevice: (endpointId: string) => invoke<void>('select_device', { endpointId }),
  setAudioFormat: (endpointId: string, format: AudioFormat) =>
    invoke<AudioFormat>('set_audio_format', { endpointId, format }),
  setDefaultDevice: (endpointId: string) => invoke<void>('set_default_device', { endpointId }),
  setVolume: (endpointId: string, volume: number) =>
    invoke<number>('set_volume', { endpointId, volume }),
  setMute: (endpointId: string, muted: boolean) => invoke<void>('set_mute', { endpointId, muted }),
  playVolumeChime: (endpointId: string) => invoke<void>('play_volume_chime', { endpointId }),

  applyHardwareControls: (endpointId: string, patch: HardwareControlsPatchArgs) =>
    invoke<HardwareState>('apply_hardware_controls', { endpointId, patch }),
  invalidatePeqRam: (endpointId: string) =>
    invoke<number>('invalidate_peq_ram', { endpointId }),
  applyPeqRam: (
    endpointId: string,
    globalGainDb: number,
    bands: PeqBand[],
    generation?: number,
  ) => invoke<boolean>('apply_peq_ram', { endpointId, globalGainDb, bands, generation }),
  commitPeqFlash: (
    endpointId: string,
    enabled: boolean,
    globalGainDb: number,
    bands: PeqBand[],
  ) => invoke<void>('commit_peq_flash', { endpointId, enabled, globalGainDb, bands }),
  setPeqEnabled: (endpointId: string, enabled: boolean) =>
    invoke<void>('set_peq_enabled', { endpointId, enabled }),
  selectPeqSlot: (endpointId: string, slot: number) =>
    invoke<HardwareState>('select_peq_slot', { endpointId, slot }),

  pickAuthorizedFile: (purpose: FileGrantPurpose, defaultName?: string | null) =>
    invoke<PickedFileGrant | null>('pick_authorized_file', {
      purpose,
      defaultName: defaultName ?? null,
    }),

  listProfiles: () => invoke<SceneProfile[]>('list_profiles'),
  saveProfile: (profile: SceneProfile) => invoke<SceneProfile[]>('save_profile', { profile }),
  deleteProfile: (profileId: string) => invoke<SceneProfile[]>('delete_profile', { profileId }),
  applyProfile: (profileId: string, deviceKey: string | null) =>
    invoke<ProfileApplyResult>('apply_profile', { profileId, deviceKey }),
  listRunningProcesses: () => invoke<string[]>('list_running_processes'),

  parseAutoEqText: (text: string, maxBands: number, gainMin: number, gainMax: number) =>
    invoke<AutoEqImportResult>('parse_autoeq_text', { text, maxBands, gainMin, gainMax }),
  exportAutoEqText: (preampDb: number, bands: PeqBand[]) =>
    invoke<string>('export_autoeq_text', { preampDb, bands }),
  importAutoEqFile: (fileToken: string, maxBands: number, gainMin: number, gainMax: number) =>
    invoke<AutoEqImportResult>('import_autoeq_file', { fileToken, maxBands, gainMin, gainMax }),
  exportAutoEqFile: (fileToken: string, preampDb: number, bands: PeqBand[]) =>
    invoke<void>('export_autoeq_file', { fileToken, preampDb, bands }),
  syncAutoEqIndex: (force: boolean) => invoke<AutoEqSyncResult>('sync_autoeq_index', { force }),
  searchAutoEqIndex: (query: string, limit?: number) =>
    invoke<AutoEqIndexEntry[]>('search_autoeq_index', { query, limit }),
  fetchAutoEqProfile: (relPath: string, targetBands: number, gainMin: number, gainMax: number) =>
    invoke<AutoEqImportResult>('fetch_autoeq_profile', { relPath, targetBands, gainMin, gainMax }),
  fitPeqFromFr: (req: Record<string, unknown>) => invoke<EqFitResult>('fit_peq_from_fr', { req }),
  getTargetCurveOverlay: (presetId: string) =>
    invoke<CurveOverlayData>('get_target_curve_overlay', { presetId }),
  readTextFile: (fileToken: string) => invoke<string>('read_text_file', { fileToken }),
  savePngFile: (fileToken: string, pngBytes: Uint8Array) =>
    invoke<void>('save_png_file', pngBytes, {
      headers: { 'x-file-token': fileToken },
    }),

  getSettings: () => invoke<AppSettings>('get_settings'),
  updateSettings: (settings: AppSettings) => invoke<AppSettings>('update_settings', { settings }),
  resetSettings: () => invoke<AppSettings>('reset_settings'),
  exportBackupFile: (fileToken: string) => invoke<void>('export_backup_file', { fileToken }),
  importBackupFile: (fileToken: string) =>
    invoke<ConfigBackup>('import_backup_file', { fileToken }),
  openDataDir: () => invoke<void>('open_data_dir'),
  getDiagnostics: () => invoke<AppDiagnostics>('get_diagnostics'),
  getSoftEqStatus: () => invoke<SoftEqEngineStatus>('get_soft_eq_status'),
  installSoftEq: () => invoke<void>('install_soft_eq'),
  cancelSoftEqInstall: () => invoke<void>('cancel_soft_eq_install'),
  installSoftEqFromFile: (fileToken: string) =>
    invoke<void>('install_soft_eq_from_file', { fileToken }),
  openSoftEqSelector: () => invoke<void>('open_soft_eq_selector'),
  openSoftEqDownloadPage: () => invoke<void>('open_soft_eq_download_page'),
  openSoftEqConfigDir: () => invoke<void>('open_soft_eq_config_dir'),

  checkForUpdates: (channel: 'stable' | 'prerelease') =>
    invoke<UpdateCheckResult>('check_for_updates', { channel }),
  getCachedUpdate: () => invoke<UpdateCheckResult | null>('get_cached_update'),
  downloadAndInstallUpdate: (assetUrl: string, assetName: string) =>
    invoke<void>('download_and_install_update', { assetUrl, assetName }),
  openExternalUrl: (url: string) => invoke<void>('open_external_url', { url }),

  getDeviceImage: (vid: number | null, pid: number | null, deviceName: string) =>
    invoke<DeviceImageResult>('get_device_image', { vid, pid, deviceName }),
  setCustomDeviceImage: (
    vid: number | null,
    pid: number | null,
    deviceName: string,
    fileToken: string,
  ) => invoke<DeviceImageResult>('set_custom_device_image', { vid, pid, deviceName, fileToken }),
  clearCustomDeviceImage: (vid: number | null, pid: number | null, deviceName: string) =>
    invoke<DeviceImageResult>('clear_custom_device_image', { vid, pid, deviceName }),
};
