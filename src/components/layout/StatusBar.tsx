import { useEffect, useState } from 'react';
import { Wifi, WifiOff } from 'lucide-react';
import { formatSpeed } from '../../lib/format';
import { useStore } from '../../lib/store';
import { appStore } from '../../stores/app';
import { queueStore, totalSpeed } from '../../stores/queue';

export function StatusBar() {
  const queue = useStore(queueStore);
  const { info } = useStore(appStore);
  const [online, setOnline] = useState(navigator.onLine);

  useEffect(() => {
    const goOnline = () => setOnline(true);
    const goOffline = () => setOnline(false);
    window.addEventListener('online', goOnline);
    window.addEventListener('offline', goOffline);
    return () => {
      window.removeEventListener('online', goOnline);
      window.removeEventListener('offline', goOffline);
    };
  }, []);

  const active = queue.items.filter((item) => item.status === 'active').length;
  const speed = totalSpeed(queue.progress);

  return (
    <footer className="flex h-8 shrink-0 items-center justify-between border-t border-line bg-surface/60 px-4 text-[11px] text-fg-3">
      <div className="flex items-center gap-4">
        <span className="inline-flex items-center gap-1.5">
          {online ? <Wifi className="size-3 text-success" /> : <WifiOff className="size-3 text-danger" />}
          {online ? 'Online' : 'Offline'}
        </span>
        <span className="tabular-nums">
          {active} active download{active === 1 ? '' : 's'}
        </span>
        <span className="tabular-nums">Total speed {active > 0 ? formatSpeed(speed) : '—'}</span>
      </div>
      <span className="tabular-nums">GS Downloader {info ? `v${info.version}` : ''}</span>
    </footer>
  );
}
