import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './app';
import { applyTheme, followSystemTheme } from './layout/theme';
import './styles.css';

// Before the first paint, so a dark-mode visitor never sees a white flash.
applyTheme();
followSystemTheme();

const el = document.getElementById('root');
if (!el) throw new Error('#root not found');
createRoot(el).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
