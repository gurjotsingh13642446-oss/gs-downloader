import type { UnlistenFn } from '@tauri-apps/api/event';
import { events, onEvent } from '../lib/ipc';
import { Store } from '../lib/store';
import type { Notification, NotificationAction, NotificationKind } from '../lib/types';
import { settingsStore } from './settings';

interface NotificationsState {
  items: Notification[];
  unread: number;
}

export const notificationsStore = new Store<NotificationsState>({ items: [], unread: 0 });

export interface Toast {
  id: string;
  kind: 'success' | 'error' | 'info' | 'warning';
  title: string;
  body?: string;
  actions?: NotificationAction[];
  /** A single call-to-action chosen by the code that raised the toast. */
  primary?: { label: string; run: () => void };
}

export const toastStore = new Store<Toast[]>([]);

export function dismissToast(id: string): void {
  toastStore.set((toasts) => toasts.filter((toast) => toast.id !== id));
}

export function pushToast(toast: Omit<Toast, 'id'>, ttlMs = 5000): void {
  const id = crypto.randomUUID();
  toastStore.set((toasts) => [...toasts.slice(-4), { ...toast, id }]);
  window.setTimeout(() => dismissToast(id), ttlMs);
}

function toastKind(kind: NotificationKind): Toast['kind'] {
  switch (kind) {
    case 'download_completed':
      return 'success';
    case 'download_failed':
      return 'error';
    case 'attention':
      return 'warning';
    default:
      return 'info';
  }
}

let sound: HTMLAudioElement | null = null;

function playSound(): void {
  try {
    sound ??= new Audio('/sounds/notify.wav');
    sound.currentTime = 0;
    void sound.play().catch(() => undefined);
  } catch {
    // Audio is optional; a failure must never break a notification.
  }
}

export async function subscribeNotifications(): Promise<UnlistenFn> {
  return onEvent<Notification>(events.notification, (notification) => {
    notificationsStore.set((state) => ({
      items: [notification, ...state.items].slice(0, 100),
      unread: state.unread + 1,
    }));
    const settings = settingsStore.get().settings;
    // When the window is in front the in-app toast is the notification; when it is in
    // the background the operating system shows it (if enabled).
    if (document.hasFocus() || !settings?.notifications.native) {
      pushToast(
        {
          kind: toastKind(notification.kind),
          title: notification.title,
          body: notification.body,
          actions: notification.actions,
        },
        notification.kind === 'download_started' ? 3000 : 8000,
      );
    }
    if (settings?.notifications.sound) playSound();
  });
}

export function markNotificationsRead(): void {
  notificationsStore.set((state) => ({ ...state, unread: 0 }));
}

export function clearNotifications(): void {
  notificationsStore.set({ items: [], unread: 0 });
}
