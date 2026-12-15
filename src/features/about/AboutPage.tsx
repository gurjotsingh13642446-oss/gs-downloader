import { ExternalLink, FolderOpen, ShieldCheck } from 'lucide-react';
import { GsAppIcon } from '../../components/shared/GsLogo';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { Badge, Button } from '../../components/ui/primitives';
import { api, errorMessage } from '../../lib/ipc';
import { useStore } from '../../lib/store';
import { appStore } from '../../stores/app';
import { pushToast } from '../../stores/notifications';

const LINKS = [
  { label: 'yt-dlp project', url: 'https://github.com/yt-dlp/yt-dlp' },
  { label: 'FFmpeg project', url: 'https://ffmpeg.org/' },
];

export default function AboutPage() {
  const { info, dependencies } = useStore(appStore);
  const open = (url: string) => {
    void api.openExternalUrl(url).catch((cause) => pushToast({ kind: 'error', title: 'The link could not be opened', body: errorMessage(cause) }));
  };

  return (
    <div className="mx-auto max-w-3xl space-y-5">
      <Card className="relative overflow-hidden p-8 text-center">
        <div className="pointer-events-none absolute inset-x-0 -top-24 mx-auto size-72 rounded-full bg-accent/14 blur-3xl" />
        <div className="relative flex flex-col items-center">
          <GsAppIcon size={104} />
          <h2 className="mt-5 text-2xl font-bold tracking-[0.18em] text-fg">GS DOWNLOADER</h2>
          <p className="mt-1 text-sm text-fg-2">Your Media. Your Control.</p>
          <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
            <Badge tone="accent">Version {info?.version ?? '—'}</Badge>
            {info ? (
              <Badge tone="neutral">
                {info.os} · {info.arch}
              </Badge>
            ) : null}
          </div>
          <p className="mt-5 max-w-lg text-sm leading-relaxed text-fg-2">
            A desktop download manager for media and files you have the right to access. Everything is processed on this computer: nothing about your downloads is uploaded anywhere.
          </p>
        </div>
      </Card>

      <div className="grid gap-5 md:grid-cols-2">
        <Card>
          <CardHeader title="Built with" description="Open-source components" />
          <CardBody className="space-y-2">
            {LINKS.map((link) => (
              <button
                key={link.url}
                type="button"
                onClick={() => open(link.url)}
                className="flex w-full items-center justify-between rounded-lg px-2 py-1.5 text-left text-sm text-fg-2 transition-colors hover:bg-surface-2 hover:text-fg"
              >
                {link.label}
                <ExternalLink className="size-3.5 text-fg-3" />
              </button>
            ))}
            <p className="px-2 pt-2 text-xs leading-relaxed text-fg-3">
              yt-dlp {dependencies?.ytdlp.version ?? ''} · FFmpeg {dependencies?.ffmpeg.version ?? ''}
            </p>
          </CardBody>
        </Card>

        <Card>
          <CardHeader title="Your data" description="Stored locally" icon={<ShieldCheck className="size-4" />} />
          <CardBody className="space-y-3">
            <p className="text-xs leading-relaxed text-fg-2">
              Settings, queue and history live in a SQLite database in the application data folder. Logs are written next to it and never leave this computer.
            </p>
            {info ? (
              <Button size="sm" icon={<FolderOpen className="size-3.5" />} onClick={() => void api.revealPath(info.data_dir).catch(() => undefined)}>
                Open data folder
              </Button>
            ) : null}
          </CardBody>
        </Card>
      </div>
    </div>
  );
}
