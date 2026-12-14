import { memo, useEffect, useRef, useState } from 'react';
import { Cpu, PanelLeft, RefreshCw, Settings, Sliders, Volume2 } from 'lucide-react';
import { t, type Lang } from '../i18n';
import type { UnifiedDevice } from '../types';
import { ScrollArea } from './ScrollArea';

interface SidebarProps {
  lang: Lang;
  collapsed: boolean;
  devices: UnifiedDevice[];
  selectedEndpointId: string | null;
  showSystemAudioBadge: boolean;
  hiddenNonHwCount: number;
  hasUpdate?: boolean;
  busy: boolean;
  onToggleCollapse: () => void;
  onSelectDevice: (endpointId: string) => void;
  onRefresh: () => void;
  onOpenSettings: () => void;
}

export const Sidebar = memo(function Sidebar({
  lang,
  collapsed,
  devices,
  selectedEndpointId,
  showSystemAudioBadge,
  hiddenNonHwCount,
  hasUpdate = false,
  busy,
  onToggleCollapse,
  onSelectDevice,
  onRefresh,
  onOpenSettings,
}: SidebarProps) {
  const toggleLabel = collapsed ? t(lang, 'expandSidebar') : t(lang, 'collapseSidebar');
  const [refreshPulse, setRefreshPulse] = useState(false);
  const spinTimerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (spinTimerRef.current !== null) window.clearTimeout(spinTimerRef.current);
    },
    [],
  );

  const handleRefreshClick = () => {
    setRefreshPulse(true);
    if (spinTimerRef.current !== null) window.clearTimeout(spinTimerRef.current);
    spinTimerRef.current = window.setTimeout(() => {
      spinTimerRef.current = null;
      setRefreshPulse(false);
    }, 650);
    onRefresh();
  };

  const isSpinning = busy || refreshPulse;

  return (
    <aside className={`sidebar ${collapsed ? 'is-collapsed' : ''}`}>
      {/* Top toggle row — icon locked at exact same (x, y) */}
      <div className="sidebar-top-row">
        <button
          type="button"
          className="nav-row"
          title={toggleLabel}
          aria-label={toggleLabel}
          aria-expanded={!collapsed}
          onClick={onToggleCollapse}
        >
          <span className="nav-icon-slot" aria-hidden="true">
            <PanelLeft size={19} strokeWidth={1.8} />
          </span>
        </button>
      </div>

      {/* Unified Device Rows — identical (x, y) icon coordinates in both states */}
      <ScrollArea className="sidebar-devices-wrap" viewportClassName="sidebar-list">
        {devices.length === 0 ? (
          <div className="sidebar-empty-hint">
            {hiddenNonHwCount > 0 ? t(lang, 'noHwDevicesFiltered') : t(lang, 'noDevices')}
          </div>
        ) : (
          devices.map((dev) => {
            const active = dev.endpointId === selectedEndpointId;
            const isHwDac = dev.capabilities !== null && !dev.capabilities.isSoftwareEq;
            const isSoftEq = dev.capabilities !== null && dev.capabilities.isSoftwareEq;
            const showSysTag = !isHwDac && !isSoftEq && showSystemAudioBadge;

            return (
              <button
                key={dev.endpointId}
                type="button"
                className={`nav-row device-row ${active ? 'active' : ''}`}
                title={dev.name}
                aria-label={dev.name}
                onClick={() => onSelectDevice(dev.endpointId)}
              >
                <span className="nav-icon-slot" aria-hidden="true">
                  {isHwDac ? (
                    <Cpu size={18} strokeWidth={1.85} />
                  ) : isSoftEq ? (
                    <Sliders size={18} strokeWidth={1.8} />
                  ) : (
                    <Volume2 size={18} strokeWidth={1.8} />
                  )}
                  {dev.isDefault && <span className="rail-default-dot" />}
                </span>
                <div className="nav-row-body device-content">
                  <span className="device-name">{dev.name}</span>
                  {(isHwDac || isSoftEq || showSysTag || dev.isDefault) && (
                    <div className="device-meta">
                      {isHwDac ? (
                        <span className="badge badge-hw">
                          <span>{dev.capabilities!.driverName}</span>
                        </span>
                      ) : isSoftEq ? (
                        <span className="badge badge-soft-eq">
                          <span>{t(lang, 'softEqBadge')}</span>
                        </span>
                      ) : (
                        showSysTag && (
                          <span className="badge badge-sys">
                            <span>{t(lang, 'systemAudio')}</span>
                          </span>
                        )
                      )}
                      {dev.isDefault && (
                        <span className="badge badge-ok">
                          <span>{t(lang, 'defaultDevice')}</span>
                        </span>
                      )}
                    </div>
                  )}
                </div>
              </button>
            );
          })
        )}
      </ScrollArea>

      {/* Unified Footer — Refresh List & Settings in exact same coordinates in both states */}
      <div className="sidebar-footer">
        <button
          type="button"
          className="nav-row"
          title={t(lang, 'refresh')}
          aria-label={t(lang, 'refresh')}
          disabled={busy}
          onClick={handleRefreshClick}
        >
          <span className="nav-icon-slot" aria-hidden="true">
            <RefreshCw
              size={17}
              strokeWidth={1.8}
              className={`refresh-icon ${isSpinning ? 'is-spinning' : ''}`}
            />
          </span>
          <span className="nav-row-label">{t(lang, 'refresh')}</span>
        </button>
        <button
          type="button"
          className="nav-row"
          title={t(lang, 'settings')}
          aria-label={t(lang, 'settings')}
          onClick={onOpenSettings}
        >
          <span className="nav-icon-slot" aria-hidden="true">
            <Settings size={18} strokeWidth={1.8} />
            {hasUpdate && <span className="nav-update-dot" />}
          </span>
          <span className="nav-row-label">{t(lang, 'settings')}</span>
        </button>
      </div>
    </aside>
  );
});
