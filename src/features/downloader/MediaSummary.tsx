import { useState } from 'react';
import { AlertTriangle, Calendar, Clock, Maximize2, Radio, User } from 'lucide-react';
import { PlatformIcon } from '../../components/shared/PlatformIcon';
import { Thumbnail } from '../../components/shared/Thumbnail';
import { Badge, Button, cx } from '../../components/ui/primitives';
import { formatBytes, formatDuration, formatUploadDate } from '../../lib/format';
import type { MediaInfo } from '../../lib/types';

export function MediaSummary({ info }: { info: MediaInfo }) {
  const [expanded, setExpanded] = useState(false);
  const isFile = info.kind === 'file';
  const description = info.description ?? '';
  const long = description.length > 220;

  return (
    <div className="flex flex-col gap-5 sm:flex-row">
      <Thumbnail
        path={info.thumbnail_path}
        name={info.file_name ?? info.title}
        alt=""
        className="aspect-video w-full shrink-0 rounded-xl sm:w-72"
        iconClassName="size-10"
      />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <Badge tone="accent">
            <PlatformIcon platform={isFile ? 'direct' : info.platform_id} className="size-3" />
            {info.platform}
          </Badge>
          {info.is_live ? (
            <Badge tone="danger">
              <Radio className="size-3" /> Live
            </Badge>
          ) : null}
          {info.max_resolution_label && !isFile ? <Badge tone="neutral">Up to {info.max_resolution_label}</Badge> : null}
        </div>
        <h2 className="mt-2 select-text text-lg font-semibold leading-snug text-fg">{info.title}</h2>
        <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-fg-2">
          {info.uploader ? (
            <span className="inline-flex items-center gap-1.5">
              <User className="size-3.5 text-fg-3" />
              {info.uploader}
            </span>
          ) : null}
          {info.duration_seconds ? (
            <span className="inline-flex items-center gap-1.5">
              <Clock className="size-3.5 text-fg-3" />
              {formatDuration(info.duration_seconds)}
            </span>
          ) : null}
          {info.upload_date ? (
            <span className="inline-flex items-center gap-1.5">
              <Calendar className="size-3.5 text-fg-3" />
              {formatUploadDate(info.upload_date)}
            </span>
          ) : null}
          {isFile && info.file_size ? (
            <span className="inline-flex items-center gap-1.5">
              <Maximize2 className="size-3.5 text-fg-3" />
              {formatBytes(info.file_size)}
            </span>
          ) : null}
        </div>
        {description ? (
          <div className="mt-3">
            <p className={cx('select-text text-xs leading-relaxed text-fg-2', !expanded && long && 'line-clamp-3')}>{description}</p>
            {long ? (
              <Button variant="ghost" size="sm" className="mt-1 -ml-3" onClick={() => setExpanded((value) => !value)}>
                {expanded ? 'Show less' : 'Show more'}
              </Button>
            ) : null}
          </div>
        ) : null}
        {info.notes.map((note) => (
          <p key={note} className="mt-3 flex items-start gap-2 rounded-lg border border-warning/25 bg-warning/8 px-3 py-2 text-xs text-warning">
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
            {note}
          </p>
        ))}
      </div>
    </div>
  );
}
