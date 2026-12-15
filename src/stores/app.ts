import { api } from '../lib/ipc';
import { Store } from '../lib/store';
import type { AppInfo, DependencyReport } from '../lib/types';

interface AppState {
  info: AppInfo | null;
  dependencies: DependencyReport | null;
}

export const appStore = new Store<AppState>({ info: null, dependencies: null });

export async function loadAppInfo(): Promise<void> {
  const info = await api.appInfo();
  appStore.set((state) => ({ ...state, info }));
}

export async function refreshDependencies(): Promise<DependencyReport> {
  const dependencies = await api.checkDependencies();
  appStore.set((state) => ({ ...state, dependencies }));
  return dependencies;
}
