import {
  Captions,
  Download,
  Film,
  History,
  House,
  Info,
  ListOrdered,
  Settings,
  type LucideIcon,
} from 'lucide-react';
import { FEATURES } from '../../lib/features';
import { formatSpeed } from '../../lib/format';
import { useStore } from '../../lib/store';
import { queueStore, totalSpeed } from '../../stores/queue';
import { navigate, uiStore, type PageId } from '../../stores/ui';
import { GsLogo } from '../shared/GsLogo';
import { cx } from '../ui/primitives';

interface NavItem {
  id: PageId;
  label: string;
  icon: LucideIcon;
}

const MAIN: NavItem[] = [
  { id: 'home', label: 'Home', icon: House },
  { id: 'downloader', label: 'Downloader', icon: Download },
  { id: 'queue', label: 'Download Queue', icon: ListOrdered },
  { id: 'history', label: 'History', icon: History },
];

const TOOLS: NavItem[] = [
  ...(FEATURES.converter ? [{ id: 'converter' as const, label: 'Video Converter', icon: Film }] : []),
  ...(FEATURES.subtitles ? [{ id: 'subtitles' as const, label: 'Subtitles', icon: Captions }] : []),
];

const SYSTEM: NavItem[] = [
  { id: 'settings', label: 'Settings', icon: Settings },
  { id: 'about', label: 'About', icon: Info },
];

function NavGroup({ items, active, badge }: { items: NavItem[]; active: PageId; badge?: number }) {
  return (
    <ul className="space-y-0.5">
      {items.map((item) => {
        const Icon = item.icon;
        const isActive = item.id === active;
        return (
          <li key={item.id}>
            <button
              type="button"
              onClick={() => navigate(item.id)}
              aria-current={isActive ? 'page' : undefined}
              className={cx(
                'group relative flex w-full items-center gap-2.5 rounded-[10px] px-3 py-2 text-left text-[13px] font-medium transition-colors',
                isActive ? 'bg-accent/14 text-fg' : 'text-fg-2 hover:bg-surface-2 hover:text-fg',
              )}
            >
              {isActive ? <span className="absolute left-0 top-1/2 h-5 w-[3px] -translate-y-1/2 rounded-r-full bg-accent" /> : null}
              <Icon className={cx('size-4 shrink-0 transition-colors', isActive ? 'text-accent' : 'text-fg-3 group-hover:text-fg-2')} />
              <span className="flex-1 truncate">{item.label}</span>
              {item.id === 'queue' && badge ? (
                <span className="rounded-full bg-accent px-1.5 py-0.5 text-[10px] font-semibold text-white tabular-nums">{badge}</span>
              ) : null}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function Sidebar() {
  const { page } = useStore(uiStore);
  const queue = useStore(queueStore);
  const active = queue.items.filter((item) => item.status === 'active').length;
  const speed = totalSpeed(queue.progress);

  return (
    <aside className="flex w-58 shrink-0 flex-col border-r border-line bg-surface/60">
      <div data-tauri-drag-region className="flex h-16 items-center gap-3 px-4">
        <GsLogo size={34} className="shrink-0 text-fg" />
        <div className="min-w-0">
          <p className="truncate text-[13px] font-bold tracking-[0.16em] text-fg">GS DOWNLOADER</p>
          <p className="truncate text-[10px] tracking-wide text-fg-3">Your Media. Your Control.</p>
        </div>
      </div>

      <nav className="flex-1 space-y-5 overflow-y-auto px-3 py-3" aria-label="Main">
        <NavGroup items={MAIN} active={page} badge={active} />
        {TOOLS.length > 0 ? (
          <div>
            <p className="mb-1.5 px-3 text-[10px] font-semibold uppercase tracking-wider text-fg-3">Tools</p>
            <NavGroup items={TOOLS} active={page} />
          </div>
        ) : null}
        <div>
          <p className="mb-1.5 px-3 text-[10px] font-semibold uppercase tracking-wider text-fg-3">System</p>
          <NavGroup items={SYSTEM} active={page} />
        </div>
      </nav>

      <div className="p-3">
        <button
          type="button"
          onClick={() => navigate('queue')}
          className="w-full rounded-xl border border-line bg-surface-2/70 p-3 text-left transition-colors hover:border-line-strong"
        >
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-medium text-fg-2">Active downloads</span>
            <span className={cx('size-2 rounded-full', active > 0 ? 'animate-pulse bg-accent-2' : 'bg-fg-3/40')} />
          </div>
          <p className="mt-1 text-lg font-semibold tabular-nums text-fg">{active}</p>
          <p className="text-[11px] tabular-nums text-fg-3">{active > 0 ? formatSpeed(speed) : 'Idle'}</p>
        </button>
      </div>
    </aside>
  );
}
