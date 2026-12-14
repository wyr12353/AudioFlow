import React from 'react';
import ReactDOM from 'react-dom/client';
import { invoke } from '@tauri-apps/api/core';
import './styles/tokens.css';
import './styles/app.css';
import { App } from './App';
import { ErrorBoundary } from './components/ErrorBoundary';

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);

// Reveal the initially-hidden window only after the first dark/light styled paint commits
requestAnimationFrame(() => {
  requestAnimationFrame(() => {
    invoke('ready_to_show').catch(() => {});
  });
});

