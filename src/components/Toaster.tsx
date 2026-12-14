import type { CSSProperties } from 'react';
import {
  CircleCheck,
  Info,
  Loader2,
  OctagonX,
  TriangleAlert,
} from 'lucide-react';
import { Toaster as Sonner, type ToasterProps } from 'sonner';

interface AudioFlowToasterProps {
  theme: ToasterProps['theme'];
}

const TOASTER_STYLE = {
  '--width': '204px',
  '--normal-bg': 'transparent',
  '--normal-text': 'var(--text-primary)',
  '--normal-border': 'transparent',
  '--border-radius': '12px',
} as CSSProperties;

export function Toaster({ theme }: AudioFlowToasterProps) {
  return (
    <Sonner
      theme={theme}
      position="bottom-right"
      offset={{ bottom: 20, right: 20 }}
      gap={8}
      duration={2400}
      style={TOASTER_STYLE}
      toastOptions={{
        classNames: {
          toast: 'af-sonner-toast',
        },
      }}
      icons={{
        success: <CircleCheck size={16} />,
        info: <Info size={16} />,
        warning: <TriangleAlert size={16} />,
        error: <OctagonX size={16} />,
        loading: <Loader2 size={16} className="af-spin" />,
      }}
    />
  );
}
