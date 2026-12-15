import { api } from '../lib/ipc';
import { Store } from '../lib/store';
import type { AppSettings } from '../lib/types';

interface SettingsState {
  settings: AppSettings | null;
}

export const settingsStore = new Store<SettingsState>({ settings: null });

/** Applies theme, accent and accessibility preferences to the document. */
export function applyAppearance(settings: AppSettings): void {
  const root = document.documentElement;
  const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  const dark = settings.appearance.theme === 'dark' || (settings.appearance.theme === 'system' && prefersDark);
  root.classList.toggle('dark', dark);
  root.dataset.accent = settings.appearance.accent;
  root.classList.toggle('reduce-motion', settings.general.reduce_motion);
  root.classList.toggle('reduce-effects', settings.general.reduce_effects);
}

let mediaQuery: MediaQueryList | null = null;

export async function loadSettings(): Promise<AppSettings> {
  const settings = await api.getSettings();
  settingsStore.set({ settings });
  applyAppearance(settings);
  if (!mediaQuery) {
    mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
    mediaQuery.addEventListener('change', () => {
      const current = settingsStore.get().settings;
      if (current) applyAppearance(current);
    });
  }
  return settings;
}

export async function updateSettings(patch: unknown): Promise<AppSettings> {
  const settings = await api.updateSettings(patch);
  settingsStore.set({ settings });
  applyAppearance(settings);
  return settings;
}

export async function resetSettings(): Promise<AppSettings> {
  const settings = await api.resetSettings();
  settingsStore.set({ settings });
  applyAppearance(settings);
  return settings;
}

export function currentSettings(): AppSettings {
  const settings = settingsStore.get().settings;
  if (!settings) throw new Error('Settings are not loaded yet.');
  return settings;
}
