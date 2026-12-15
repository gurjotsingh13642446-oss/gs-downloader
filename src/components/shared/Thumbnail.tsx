import { useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { Archive, File, FileText, FileDown, Film, Image as ImageIcon, Music } from 'lucide-react';
import { cx } from '../ui/primitives';

const VIDEO = new Set(['mp4', 'mkv', 'webm', 'mov', 'avi', 'flv', 'wmv', 'm4v', 'mpg', 'mpeg', 'ts']);
const AUDIO = new Set(['mp3', 'm4a', 'wav', 'flac', 'ogg', 'opus', 'aac', 'wma']);
const IMAGE = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'svg', 'bmp', 'avif']);
const ARCHIVE = new Set(['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz', 'iso', 'dmg']);
const DOCUMENT = new Set(['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'csv', 'epub']);

export function fileIconFor(name: string | null | undefined) {
  const extension = (name ?? '').split('.').pop()?.toLowerCase() ?? '';
  if (VIDEO.has(extension)) return Film;
  if (AUDIO.has(extension)) return Music;
  if (IMAGE.has(extension)) return ImageIcon;
  if (ARCHIVE.has(extension)) return Archive;
  if (DOCUMENT.has(extension)) return FileText;
  if (!extension) return FileDown;
  return File;
}

/** Shows a cached thumbnail (served through the asset protocol) or a file-type glyph. */
export function Thumbnail({
  path,
  name,
  alt,
  className,
  iconClassName,
}: {
  path: string | null | undefined;
  name: string | null | undefined;
  alt: string;
  className?: string;
  iconClassName?: string;
}) {
  const [failed, setFailed] = useState(false);
  const Icon = fileIconFor(name);
  return (
    <div className={cx('relative flex items-center justify-center overflow-hidden bg-surface-3', className)}>
      {path && !failed ? (
        <img
          src={convertFileSrc(path)}
          alt={alt}
          loading="lazy"
          decoding="async"
          onError={() => setFailed(true)}
          className="size-full object-cover"
        />
      ) : (
        <Icon className={cx('size-1/3 text-fg-3', iconClassName)} aria-hidden />
      )}
    </div>
  );
}
