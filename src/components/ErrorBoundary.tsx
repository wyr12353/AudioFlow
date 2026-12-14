import { Component, type ErrorInfo, type ReactNode } from 'react';

interface ErrorBoundaryProps {
  children: ReactNode;
}

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error('[AudioFlow ErrorBoundary]', error, info.componentStack);
  }

  render() {
    if (!this.state.error) {
      return this.props.children;
    }
    const isEn = !document.documentElement.lang.startsWith('zh');
    return (
      <div
        role="alert"
        style={{
          height: '100vh',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          padding: 24,
          background: 'var(--bg-canvas)',
          color: 'var(--text-primary)',
        }}
      >
        <div
          className="card"
          style={{
            maxWidth: 480,
            width: '100%',
            padding: 24,
            display: 'flex',
            flexDirection: 'column',
            gap: 12,
          }}
        >
          <h2 style={{ margin: 0, fontSize: 18 }}>
            {isEn ? 'AudioFlow encountered an unexpected error' : 'AudioFlow 遇到了意外界面错误'}
          </h2>
          <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)', wordBreak: 'break-word' }}>
            {this.state.error.message || String(this.state.error)}
          </p>
          <div style={{ display: 'flex', gap: 10, justifyContent: 'flex-end', marginTop: 6 }}>
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => window.location.reload()}
            >
              {isEn ? 'Reload Interface' : '重新加载界面'}
            </button>
          </div>
        </div>
      </div>
    );
  }
}
