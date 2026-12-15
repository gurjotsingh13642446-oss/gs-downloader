import { lazy, Suspense, type LazyExoticComponent } from 'react';
import { AnimatePresence, MotionConfig, motion } from 'framer-motion';
import { Sidebar } from './components/layout/Sidebar';
import { StatusBar } from './components/layout/StatusBar';
import { TopBar, useQuitConfirmation } from './components/layout/TopBar';
import { ConfirmDialog, ToastViewport } from './components/ui/overlays';
import { Skeleton } from './components/ui/primitives';
import { FEATURES } from './lib/features';
import { api, errorMessage, events } from './lib/ipc';
import { useBackendEvent } from './lib/hooks';
import { useStore } from './lib/store';
import type { DetectedLink } from './lib/types';
import { analysisStore } from './stores/analysis';
import { pushToast } from './stores/notifications';
import { navigate, uiStore, type PageId } from './stores/ui';

const HomePage = lazy(() => import('./features/home/HomePage'));
const DownloaderPage = lazy(() => import('./features/downloader/DownloaderPage'));
const QueuePage = lazy(() => import('./features/queue/QueuePage'));
const HistoryPage = lazy(() => import('./features/history/HistoryPage'));
const ConverterPage = lazy(() => import('./features/converter/ConverterPage'));
const SubtitlesPage = lazy(() => import('./features/subtitles/SubtitlesPage'));
const SettingsPage = lazy(() => import('./features/settings/SettingsPage'));
const AboutPage = lazy(() => import('./features/about/AboutPage'));

const PAGES: Partial<Record<PageId, LazyExoticComponent<() => React.JSX.Element | null>>> = {
  home: HomePage,
  downloader: DownloaderPage,
  queue: QueuePage,
  history: HistoryPage,
  converter: FEATURES.converter ? ConverterPage : HomePage,
  subtitles: FEATURES.subtitles ? SubtitlesPage : HomePage,
  settings: SettingsPage,
  about: AboutPage,
};

function PageFallback() {
  return (
    <div className="space-y-4" aria-busy="true">
      <Skeleton className="h-30 w-full" />
      <div className="grid grid-cols-4 gap-4">
        {[0, 1, 2, 3].map((index) => (
          <Skeleton key={index} className="h-22" />
        ))}
      </div>
      <Skeleton className="h-64 w-full" />
    </div>
  );
}

export default function App() {
  const { page } = useStore(uiStore);
  useQuitConfirmation();

  // A supported link was copied: offer it, never download it automatically.
  useBackendEvent<DetectedLink>(events.clipboardUrl, (link) => {
    pushToast(
      {
        kind: 'info',
        title: `${link.platform} link detected`,
        body: link.url,
        primary: {
          label: 'Review and download',
          run: () => {
            analysisStore.set({ url: link.url, info: null, loading: true, error: null });
            navigate('downloader');
            void api
              .analyzeUrl(link.url)
              .then((info) => analysisStore.set({ url: link.url, info, loading: false, error: null }))
              .catch((cause) => {
                analysisStore.set({ url: link.url, info: null, loading: false, error: { code: 'internal', message: errorMessage(cause) } });
              });
          },
        },
      },
      12000,
    );
  });

  const Page = PAGES[page] ?? HomePage;

  return (
    <MotionConfig reducedMotion="user">
      <div className="gs-ambient flex h-full w-full overflow-hidden bg-bg text-fg">
        <Sidebar />
        <div className="flex min-w-0 flex-1 flex-col">
          <TopBar />
          <main className="relative min-h-0 flex-1 overflow-y-auto px-6 py-5">
            <div className="mx-auto max-w-6xl">
              <AnimatePresence mode="wait" initial={false}>
                <motion.div
                  key={page}
                  initial={{ opacity: 0, y: 6 }}
                  animate={{ opacity: 1, y: 0 }}
                  exit={{ opacity: 0, y: -4 }}
                  transition={{ duration: 0.16, ease: 'easeOut' }}
                >
                  <Suspense fallback={<PageFallback />}>
                    <Page />
                  </Suspense>
                </motion.div>
              </AnimatePresence>
            </div>
          </main>
          <StatusBar />
        </div>
      </div>
      <ConfirmDialog />
      <ToastViewport />
    </MotionConfig>
  );
}
