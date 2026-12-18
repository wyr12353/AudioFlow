import type { Lang } from './i18n';

export type FilterType = 'PK' | 'LSQ' | 'HSQ' | 'LP' | 'HP';
export type DacFilter = 'FastLL' | 'FastPC' | 'SlowLL' | 'SlowPC' | 'NonOS';
export type GainMode = 'Low' | 'Medium' | 'High';
export type DacWorkMode = 'ClassAB' | 'ClassH';

export interface PeqBand {
  index: number;
  enabled: boolean;
  filterType: FilterType;
  freq: number;
  gain: number;
  q: number;
}

export interface AudioFormat {
  channels: number;
  bitDepth: number;
  sampleRate: number;
}

export interface WorkModeLabels {
  abZh: string;
  abEn: string;
  hZh: string;
  hEn: string;
}

export interface ExtraControlOption {
  value: number;
  label: string;
}

export type ExtraControlSpec =
  | {
      key: string;
      labelZh: string;
      labelEn: string;
      reloadsState?: boolean;
      kind: 'toggle';
    }
  | {
      key: string;
      labelZh: string;
      labelEn: string;
      reloadsState?: boolean;
      kind: 'select';
      options: ExtraControlOption[];
    }
  | {
      key: string;
      labelZh: string;
      labelEn: string;
      reloadsState?: boolean;
      kind: 'slider';
      min: number;
      max: number;
      step: number;
      scale: number;
      unit: string;
    };

export interface DriverCapabilities {
  driverId: string;
  driverName: string;
  schemeLabel: string | null;
  peqBands: number;
  peqGainMin: number;
  peqGainMax: number;
  peqQMax?: number | null;
  filterTypes: FilterType[];
  supportsRamPreview: boolean;
  hasPeqToggle: boolean;
  hasGlobalGain: boolean;
  globalGainRangeDb?: [number, number] | null;
  hasGainMode: boolean;
  hasMediumGain?: boolean;
  hasDacFilter: boolean;
  dacFilters?: DacFilter[];
  hasDacWorkMode: boolean;
  dacWorkModeLabels?: WorkModeLabels | null;
  hasDacBalance: boolean;
  balanceMax?: number | null;
  hasMicGain: boolean;
  hasLedSwitch: boolean;
  hasDreSwitch?: boolean;
  hasDepopSwitch?: boolean;
  peqSlots?: ExtraControlOption[];
  extraControls?: ExtraControlSpec[];
  isSoftwareEq: boolean;
  writeOnly?: boolean;
  instantCommit?: boolean;
}

export interface SoftEqEngineStatus {
  installed: boolean;
  installPath: string | null;
  configPath: string | null;
  selectorExe: string | null;
  includeActive: boolean;
  installerVersion: string;
  downloadUrl: string;
}

export interface SoftEqDeviceStatus {
  engineInstalled: boolean;
  endpointEnabled: boolean;
  enhancementsDisabled: boolean;
}

export interface SoftEqInstallProgress {
  stage: 'downloading' | 'installing' | 'selecting' | 'done' | 'canceled' | 'error';
  downloadedBytes: number;
  totalBytes: number;
  percent: number | null;
  message: string | null;
}

export interface HardwareState {
  firmwareVersion: string | null;
  peqSlot: number;
  peqEnabled: boolean;
  globalGainDb: number;
  bands: PeqBand[];
  gainMode: GainMode | null;
  dacFilter: DacFilter | null;
  dacWorkMode: DacWorkMode | null;
  dacBalance: number | null;
  micGainDb: number | null;
  ledEnabled: boolean | null;
  dreEnabled?: boolean | null;
  depopEnabled?: boolean | null;
  extraValues?: Record<string, number>;
}

export type DeviceArtworkKind =
  | 'dongle'
  | 'desktop'
  | 'overear'
  | 'iem'
  | 'wireless'
  | 'system'
  | 'unknown';

export interface UnifiedDevice {
  deviceKey: string;
  endpointId: string;
  name: string;
  isDefault: boolean;
  volume: number;
  muted: boolean;
  currentFormat: AudioFormat | null;
  supportedFormats: AudioFormat[];
  vid: number | null;
  pid: number | null;
  manufacturer: string | null;
  product: string | null;
  serial: string | null;
  hidPath: string | null;
  capabilities: DriverCapabilities | null;
  hardware: HardwareState | null;
  softEqStatus: SoftEqDeviceStatus | null;
  artKind: DeviceArtworkKind;
}

export interface HardwareSnapshot {
  peqEnabled: boolean;
  globalGainDb: number;
  bands: PeqBand[];
  gainMode: GainMode | null;
  dacFilter: DacFilter | null;
  dacWorkMode: DacWorkMode | null;
  dacBalance: number | null;
  micGainDb: number | null;
  ledEnabled: boolean | null;
  dreEnabled?: boolean | null;
  depopEnabled?: boolean | null;
  extraValues?: Record<string, number>;
}

export interface SceneProfile {
  id: string;
  name: string;
  deviceKey: string | null;
  autoApplyOnConnect: boolean;
  audioFormat: AudioFormat | null;
  hardware: HardwareSnapshot | null;
  volume?: number | null;
  triggerProcesses?: string[];
}

export interface ProcessSwitchEvent {
  deviceKey: string;
  endpointId: string;
  profileId: string | null;
  profileName: string | null;
  processName: string;
  restored: boolean;
}

export interface WindowBounds {
  x: number;
  y: number;
  width: number;
  height: number;
  maximized: boolean;
}

export interface AppSettings {
  theme: 'system' | 'light' | 'dark';
  language: Lang;
  dashboardLayout: 'bento' | 'immersive';
  chromeMaterial: 'none' | 'mica' | 'tabbed' | 'acrylic';
  showSystemAudioBadge: boolean;
  hideNonHardwareDevices: boolean;
  rememberWindowBounds: boolean;
  windowBounds?: WindowBounds | null;
  startAlwaysOnTop: boolean;
  dashboardShowFormat: boolean;
  dashboardShowAmp: boolean;
  dashboardShowDacFilter: boolean;
  dashboardShowBalance: boolean;
  dashboardShowMicGain: boolean;
  dashboardShowPeq: boolean;
  closeToTray: boolean;
  autostart: boolean;
  startToTray: boolean;
  trayShowProfiles: boolean;
  trayShowGain: boolean;
  trayShowLed: boolean;
  trayShowFormats: boolean;
  autoApplyOnConnect: boolean;
  autoSwitchByProcess: boolean;
  autoSwitchDefaultOnDacConnect: boolean;
  autoPreampDefault: boolean;
  safeVolumeLimitEnabled: boolean;
  safeVolumeLimitPercent: number;
  peqLiveRamPreview: boolean;
  autoCheckUpdates: boolean;
  updateChannel: 'stable' | 'prerelease';
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  isPrerelease: boolean;
  releaseNotes: string;
  releaseUrl: string;
  assetName: string | null;
  assetUrl: string | null;
  assetSize: number;
  checksumUrl?: string | null;
  publishedAt: string | null;
}

export interface AppUpdateProgress {
  stage: 'downloading' | 'launching' | 'error';
  downloadedBytes: number;
  totalBytes: number;
  percent: number | null;
  message: string | null;
}

export interface ConfigBackup {
  version: number;
  settings: AppSettings;
  profiles: SceneProfile[];
}

export interface DriverBrandInfo {
  id: string;
  name: string;
  brandsZh: string;
  brandsEn: string;
  protocol: string;
}

export interface AppDiagnostics {
  appVersion: string;
  dataDir: string;
  singleInstanceActive: boolean;
  supportedDrivers: DriverBrandInfo[];
  devices: UnifiedDevice[];
  recentLogs?: string[];
}

export interface AutoEqIndexEntry {
  name: string;
  relPath: string;
  source: string;
  formFactor: string;
}

export interface AutoEqSyncResult {
  count: number;
  updated: boolean;
  fromCache: boolean;
  updatedAt: number;
}

export interface CurveOverlayData {
  measuredLabel: string | null;
  targetLabel: string;
  measuredDb: number[] | null;
  targetDb: number[];
}

export interface EqFitResult {
  bands: PeqBand[];
  recommendedPreampDb: number;
  rmseBeforeDb: number;
  rmseAfterDb: number;
  overlay: CurveOverlayData;
}

export interface PeqSlotSnapshot {
  bands: PeqBand[];
  globalGainDb: number;
}

export interface AutoEqImportResult {
  preampDb: number;
  bands: PeqBand[];
  truncated: boolean;
}

export interface DeviceImageResult {
  dataUrl: string | null;
  source: 'custom' | 'fallback';
}

export interface ProfileApplyResult {
  device: UnifiedDevice;
  skippedParts: string[];
}

export type FileGrantPurpose =
  | 'import_autoeq'
  | 'export_autoeq'
  | 'import_backup'
  | 'export_backup'
  | 'install_soft_eq'
  | 'read_fr_text'
  | 'save_share_png'
  | 'custom_device_image';

export interface PickedFileGrant {
  token: string;
  displayName: string;
}
