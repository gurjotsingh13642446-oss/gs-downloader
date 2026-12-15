import { useId } from 'react';
import { cx } from '../ui/primitives';

/** The GS Downloader mark: a "G" whose crossbar becomes a download arrow. */
export function GsLogo({ size = 32, className }: { size?: number; className?: string }) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '');
  const gradient = `url(#gs-arrow-${id})`;
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" className={className} role="img" aria-label="GS Downloader">
      <defs>
        <linearGradient id={`gs-arrow-${id}`} gradientUnits="userSpaceOnUse" x1="512" y1="350" x2="512" y2="688">
          <stop offset="0" stopColor="#8F73FF" />
          <stop offset="1" stopColor="#3FD9F5" />
        </linearGradient>
      </defs>
      <path d="M 782 512 L 512 512" fill="none" stroke={gradient} strokeWidth="64" />
      <path d="M 512 350 L 512 640" fill="none" stroke={gradient} strokeWidth="64" strokeLinecap="round" />
      <path d="M 414 590 L 512 688 L 610 590" fill="none" stroke={gradient} strokeWidth="64" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M 712.6 331.3 A 270 270 0 1 0 782 512" fill="none" stroke="currentColor" strokeWidth="88" strokeLinecap="round" />
    </svg>
  );
}

/** The application icon with its rounded-square background. */
export function GsAppIcon({ size = 96, className }: { size?: number; className?: string }) {
  return (
    <div
      className={cx('relative inline-flex items-center justify-center rounded-[22%]', className)}
      style={{
        width: size,
        height: size,
        background: 'linear-gradient(135deg, #131A36 0%, #1A1F42 55%, #2B2060 100%)',
        boxShadow: '0 18px 40px -18px rgba(124, 92, 255, 0.55), inset 0 0 0 1px rgba(255, 255, 255, 0.08)',
      }}
    >
      <GsLogo size={Math.round(size * 0.74)} className="text-white" />
    </div>
  );
}
