import type { UnlistenFn } from '@tauri-apps/api/event';
import { api, events, onEvent } from '../lib/ipc';
import { Store } from '../lib/store';
import type { QueueItem, TransferProgress } from '../lib/types';

interface QueueState {
  items: QueueItem[];
  progress: Record<string, TransferProgress>;
}

export const queueStore = new Store<QueueState>({ items: [], progress: {} });

function splitProgress(items: QueueItem[]): Record<string, TransferProgress> {
  const progress: Record<string, TransferProgress> = {};
  for (const item of items) {
    if (item.progress) progress[item.id] = item.progress;
  }
  return progress;
}

export async function loadQueue(): Promise<void> {
  const items = await api.queueList();
  queueStore.set({ items, progress: splitProgress(items) });
}

interface QueueItemEvent {
  action: 'added' | 'updated' | 'removed' | 'cleared' | 'reordered';
  item: QueueItem | null;
}

function applyItemEvent(event: QueueItemEvent): void {
  queueStore.set((state) => {
    let items = state.items;
    const progress = { ...state.progress };
    const item = event.item;
    switch (event.action) {
      case 'added':
        if (item && !items.some((existing) => existing.id === item.id)) items = [...items, item];
        break;
      case 'updated':
        if (item) {
          items = items.some((existing) => existing.id === item.id)
            ? items.map((existing) => (existing.id === item.id ? item : existing))
            : [...items, item];
          if (item.status === 'active') {
            if (item.progress) progress[item.id] = item.progress;
          } else {
            delete progress[item.id];
          }
        }
        break;
      case 'removed':
        if (item) {
          items = items.filter((existing) => existing.id !== item.id);
          delete progress[item.id];
        }
        break;
      case 'cleared':
        items = items.filter((existing) => existing.status === 'active');
        for (const id of Object.keys(progress)) {
          if (!items.some((existing) => existing.id === id)) delete progress[id];
        }
        break;
      case 'reordered':
        break;
    }
    return { items: [...items].sort((a, b) => a.position - b.position), progress };
  });
  if (event.action === 'reordered') {
    void loadQueue();
  }
}

export async function subscribeQueue(): Promise<UnlistenFn[]> {
  const unlistenItem = await onEvent<QueueItemEvent>(events.queueItem, applyItemEvent);
  const unlistenProgress = await onEvent<TransferProgress>(events.queueProgress, (payload) => {
    queueStore.set((state) => {
      const item = state.items.find((existing) => existing.id === payload.id);
      if (!item || item.status !== 'active') return state;
      return { ...state, progress: { ...state.progress, [payload.id]: payload } };
    });
  });
  return [unlistenItem, unlistenProgress];
}

export function activeItems(items: QueueItem[]): QueueItem[] {
  return items.filter((item) => item.status === 'active');
}

export function totalSpeed(progress: Record<string, TransferProgress>): number {
  return Object.values(progress).reduce((sum, entry) => sum + (entry.speed_bps || 0), 0);
}
