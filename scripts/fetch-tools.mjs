#!/usr/bin/env node
// Downloads the Windows sidecar tools (yt-dlp, FFmpeg, ffprobe) into src-tauri/tools
// and verifies every file against src-tauri/tools/tools.lock.json.
//
//   node scripts/fetch-tools.mjs [--out <dir>]
//
// Nothing is written unless its SHA-256 matches the lock file.

import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const outIndex = args.indexOf('--out');
const outDir = resolve(outIndex >= 0 ? args[outIndex + 1] : join(root, 'src-tauri', 'tools'));
const lock = JSON.parse(readFileSync(join(root, 'src-tauri', 'tools', 'tools.lock.json'), 'utf8'));

const sha256 = (buffer) => createHash('sha256').update(buffer).digest('hex');

async function download(url) {
  const response = await fetch(url, { redirect: 'follow' });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return Buffer.from(await response.arrayBuffer());
}

function extract(zipPath, entry, target) {
  if (process.platform === 'win32') {
    // Windows ships bsdtar, which reads zip archives. PowerShell's Expand-Archive
    // fails on this archive ("Cannot find an overload for ExtractToDirectory"), so it
    // is not used. The archive's folder structure is kept; `ensure` finds the file.
    execFileSync('tar', ['-xf', zipPath, '-C', target], { stdio: 'inherit' });
  } else {
    execFileSync('unzip', ['-o', '-q', '-j', zipPath, entry, '-d', target], { stdio: 'inherit' });
  }
}

async function ensure(tool) {
  const target = join(outDir, tool.file);
  if (existsSync(target) && sha256(readFileSync(target)) === tool.sha256) {
    console.log(`${tool.file}: up to date`);
    return;
  }
  console.log(`${tool.file}: downloading ${tool.source}`);
  const data = await download(tool.source);
  if (tool.archivePath) {
    if (tool.archiveSha256 && sha256(data) !== tool.archiveSha256) {
      throw new Error(`${tool.file}: archive checksum mismatch`);
    }
    const work = mkdtempSync(join(tmpdir(), 'gs-tools-'));
    try {
      const zip = join(work, 'archive.zip');
      writeFileSync(zip, data);
      extract(zip, tool.archivePath, work);
      // unzip -j flattens the archive's folders; tar and Expand-Archive keep them.
      const extracted = [join(work, tool.file), join(work, ...tool.archivePath.split('/'))].find((candidate) =>
        existsSync(candidate),
      );
      if (!extracted) throw new Error(`${tool.file}: not found after extraction`);
      if (sha256(readFileSync(extracted)) !== tool.sha256) {
        throw new Error(`${tool.file}: checksum mismatch`);
      }
      copyFileSync(extracted, target);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  } else {
    if (sha256(data) !== tool.sha256) throw new Error(`${tool.file}: checksum mismatch`);
    writeFileSync(target, data);
  }
  console.log(`${tool.file}: verified`);
}

mkdirSync(outDir, { recursive: true });
for (const tool of lock.tools) {
  await ensure(tool);
}
