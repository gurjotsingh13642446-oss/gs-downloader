import { Store } from '../lib/store';
import type { AppError, MediaInfo } from '../lib/types';

interface AnalysisState {
  url: string;
  info: MediaInfo | null;
  loading: boolean;
  error: AppError | null;
}

/** The link currently being prepared on the Downloader page. */
export const analysisStore = new Store<AnalysisState>({ url: '', info: null, loading: false, error: null });
