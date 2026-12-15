try {
  const saved = localStorage.getItem('audioflow-theme');
  if (saved === 'light' || saved === 'dark') {
    const meta = document.querySelector('meta[name="color-scheme"]');
    if (meta) meta.content = saved;
  }
  const mat = localStorage.getItem('audioflow-chrome-material');
  if (mat === 'mica' || mat === 'tabbed' || mat === 'acrylic') {
    document.documentElement.dataset.chromeMaterial = mat;
  }
} catch {}
