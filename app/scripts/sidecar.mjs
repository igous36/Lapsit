// Builds the recorder and copies it as a Tauri sidecar

import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const release = process.argv.includes('--release');
const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '..', '..');
const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (.+)$/m)[1].trim();
const args = ['build', '-p', 'lapsit-recorder', '--bin', 'lapsit-recorder'];
if (release) args.push('--release');
execFileSync('cargo', args, { cwd: repo, stdio: 'inherit' });
const ext = host.includes('windows') ? '.exe' : '';
const targetDir = process.env.CARGO_TARGET_DIR ? resolve(repo, process.env.CARGO_TARGET_DIR) : join(repo, 'target');
const from = join(targetDir, release ? 'release' : 'debug', `lapsit-recorder${ext}`);
const toDir = join(here, '..', 'src-tauri', 'binaries');
mkdirSync(toDir, { recursive: true });
const to = join(toDir, `lapsit-recorder-${host}${ext}`);
copyFileSync(from, to);
console.log(`sidecar: ${to}`);
