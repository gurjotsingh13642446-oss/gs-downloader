# Security and privacy

## Principles

- Everything about downloading and file processing happens on the user's computer.
- No analytics, no telemetry, no upload of download history.
- The application never bypasses DRM, paywalls, private-content restrictions, regional
  blocks or sign-in requirements. yt-dlp is started with `--no-geo-bypass`, and
  protected formats are never selectable.

## URL handling

Every URL passes `security::url::validate_url` before it reaches the network:

- only `http` and `https` are accepted; `file:`, `javascript:`, `data:`, `ftp:` and
  similar schemes are rejected;
- embedded credentials are rejected;
- control characters and overlong input are rejected;
- fragments are stripped.

## File names and paths

Names that come from servers or media titles are untrusted. `security::filename`
reduces them to a single safe component: illegal and invisible characters (including
bidirectional overrides) are removed, Windows reserved device names are avoided, and
length is bounded. Downloads never overwrite an existing file; a counter is appended.
`security::path` makes sure a name cannot escape its folder.

## Process execution

yt-dlp, FFmpeg and ffprobe are started directly with an argument vector. No shell is
involved, no user string is concatenated into a command, and the URL is always passed
after `--` (or as a `file:` argument) so it cannot be read as an option. yt-dlp runs
with `--ignore-config` so a configuration file on the machine cannot change its
behaviour. On Windows the tools start without a console window, and cancelling a
download stops the whole process tree.

## Filesystem access

The webview cannot touch the filesystem directly. Commands that open, reveal, convert
or delete files accept only absolute paths that are either inside an approved folder
(the download folders, or a folder the user picked in a native dialog or dropped onto
the window) or recorded in the download history. Clearing the history never deletes
files; deleting a file is a separate, explicit action.

## Webview

- Content Security Policy: `default-src 'self'`, scripts from the application only, no
  remote images. Thumbnails are fetched by the backend and served from the local cache
  through the asset protocol.
- The capability file grants `core:default` only. Privileged operations go through
  typed Rust commands.

## Updates

Application updates are installed only after the Tauri updater has verified the
signature against the public key compiled into the application. Unverified downloads
are never executed. Until a publisher key and an update server are configured, the
update check reports that updates are not configured.

## Logs

Logs are written to the application data folder. Query strings are stripped from URLs
before they are logged (they can contain tokens); this can be turned off in
Settings → Privacy. Exporting diagnostics writes a JSON file to the download folder
and includes settings, tool versions and recent logs — nothing else.
