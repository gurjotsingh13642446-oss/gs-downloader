import { useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from 'react';
import { ClipboardPaste, Link2, Loader2, X } from 'lucide-react';
import { api } from '../../lib/ipc';
import { extractUrl } from '../../lib/clipboard';
import { cx, IconButton } from '../ui/primitives';

export function UrlInput({
  value,
  onChange,
  onSubmit,
  loading = false,
  placeholder = 'Paste a link to download',
  size = 'lg',
  autoFocus = false,
  id,
}: {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  loading?: boolean;
  placeholder?: string;
  size?: 'lg' | 'md';
  autoFocus?: boolean;
  id?: string;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);

  const acceptText = (text: string) => {
    const url = extractUrl(text) ?? text.trim();
    if (url) onChange(url);
    inputRef.current?.focus();
  };

  const pasteFromClipboard = async () => {
    const text = await api.readClipboardText();
    if (text) acceptText(text);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      if (!loading && value.trim()) onSubmit();
    }
  };

  const onPaste = (event: ClipboardEvent<HTMLInputElement>) => {
    const text = event.clipboardData.getData('text/plain');
    const url = extractUrl(text);
    // A link embedded in copied text is reduced to the link itself.
    if (url && url !== text.trim()) {
      event.preventDefault();
      onChange(url);
    }
  };

  const onDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragging(false);
    const text = event.dataTransfer.getData('text/uri-list') || event.dataTransfer.getData('text/plain');
    if (text) acceptText(text);
  };

  return (
    <div
      onDragOver={(event) => {
        event.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={onDrop}
      className={cx(
        'group relative flex items-center rounded-xl border bg-surface-2 transition-[border-color,box-shadow,background-color]',
        dragging ? 'border-accent shadow-[0_0_0_3px_color-mix(in_oklab,var(--gs-accent)_25%,transparent)]' : 'border-line focus-within:border-accent focus-within:bg-surface',
      )}
    >
      <span className={cx('pointer-events-none absolute left-3.5 flex text-fg-3', size === 'lg' ? 'size-5' : 'size-4')}>
        {loading ? <Loader2 className="size-full animate-spin text-accent" /> : <Link2 className="size-full" />}
      </span>
      <input
        ref={inputRef}
        id={id}
        type="url"
        inputMode="url"
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        autoFocus={autoFocus}
        value={value}
        placeholder={placeholder}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={onKeyDown}
        onPaste={onPaste}
        aria-label="Media or file link"
        className={cx(
          'w-full bg-transparent text-fg placeholder:text-fg-3 focus:outline-none',
          size === 'lg' ? 'h-13 pl-11 pr-24 text-[15px]' : 'h-10 pl-10 pr-20 text-sm',
        )}
      />
      <div className="absolute right-2 flex items-center gap-0.5">
        {value ? (
          <IconButton label="Clear link" onClick={() => {
            onChange('');
            inputRef.current?.focus();
          }}>
            <X className="size-4" />
          </IconButton>
        ) : null}
        <IconButton label="Paste from clipboard" onClick={() => void pasteFromClipboard()}>
          <ClipboardPaste className="size-4" />
        </IconButton>
      </div>
    </div>
  );
}
