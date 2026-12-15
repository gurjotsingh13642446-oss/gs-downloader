import '@fontsource-variable/inter';
import './styles/theme.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import { api, errorMessage } from './lib/ipc';
import { loadAppInfo } from './stores/app';
import { subscribeNotifications } from './stores/notifications';
import { loadQueue, subscribeQueue } from './stores/queue';
import { loadSettings } from './stores/settings';

const SPLASH_STEPS = ['Loading preferences…', 'Restoring the download queue…', 'Preparing the interface…'];

function setSplashStep(index: number): void {
  const tag = document.querySelector('#boot-splash .boot-tag');
  if (tag) tag.textContent = SPLASH_STEPS[Math.min(index, SPLASH_STEPS.length - 1)];
}

function showBootFailure(message: string): void {
  const splash = document.getElementById('boot-splash');
  if (!splash) return;
  splash.innerHTML = '';
  const title = document.createElement('div');
  title.className = 'boot-name';
  title.textContent = 'GS DOWNLOADER';
  const body = document.createElement('div');
  body.className = 'boot-tag';
  body.style.maxWidth = '420px';
  body.style.textAlign = 'center';
  body.style.lineHeight = '1.6';
  body.textContent = `The application could not start. ${message}`;
  splash.append(title, body);
}

async function boot(): Promise<void> {
  const container = document.getElementById('root');
  if (!container) return;
  const root = createRoot(container);
  try {
    setSplashStep(0);
    await loadSettings();
    setSplashStep(1);
    await Promise.all([loadQueue(), subscribeQueue(), subscribeNotifications()]);
    setSplashStep(2);
    await loadAppInfo();
    root.render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    await api.appReady();
  } catch (error) {
    showBootFailure(errorMessage(error));
    return;
  }
  const splash = document.getElementById('boot-splash');
  if (splash) {
    splash.style.opacity = '0';
    window.setTimeout(() => splash.remove(), 360);
  }
}

void boot();
