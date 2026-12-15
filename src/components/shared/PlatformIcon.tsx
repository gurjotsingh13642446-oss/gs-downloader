import {
  Archive,
  Clapperboard,
  FileDown,
  Globe,
  Music,
  Newspaper,
  Tv,
  type LucideIcon,
} from 'lucide-react';

const PLATFORM_ICONS: Record<string, LucideIcon> = {
  youtube: Tv,
  vimeo: Tv,
  dailymotion: Tv,
  twitch: Tv,
  bilibili: Tv,
  niconico: Tv,
  odysee: Tv,
  rumble: Tv,
  kick: Tv,
  streamable: Tv,
  ted: Tv,
  pbs: Tv,
  bbc: Tv,
  tiktok: Clapperboard,
  soundcloud: Music,
  bandcamp: Music,
  mixcloud: Music,
  archive: Archive,
  nytimes: Newspaper,
  direct: FileDown,
  generic: Globe,
};

/** A neutral glyph for a source platform. The set is deliberately small and generic. */
export function PlatformIcon({ platform, className }: { platform: string; className?: string }) {
  const Icon = PLATFORM_ICONS[platform.toLowerCase()] ?? Globe;
  return <Icon className={className} aria-hidden />;
}
