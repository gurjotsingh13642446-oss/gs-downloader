import { Store } from '../lib/store';

export type PageId =
  | 'home'
  | 'downloader'
  | 'queue'
  | 'history'
  | 'converter'
  | 'subtitles'
  | 'settings'
  | 'about';

interface UiState {
  page: PageId;
  /** Search text in the top bar. */
  search: string;
  /** Search text applied to the history page. */
  historySearch: string;
}

export const uiStore = new Store<UiState>({ page: 'home', search: '', historySearch: '' });

export function navigate(page: PageId, options?: { historySearch?: string }): void {
  uiStore.set((state) => ({
    ...state,
    page,
    historySearch: options?.historySearch ?? state.historySearch,
  }));
}
