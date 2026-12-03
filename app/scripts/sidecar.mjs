// 编录制服务，复制成 Tauri 的 sidecar（src-tauri/binaries/lapsit-recorder-<目标三元组>.exe）。
// Tauri 编译时要求这个文件存在，安装包里它和 Lapsit.exe 放在一起。
//   node scripts/sidecar.mjs            调试版（npm run app:dev 用）
//   node scripts/sidecar.mjs --release  发布版（npm run app:build 用）
// 内存紧张时（开着 Photoshop）先设 CARGO_BUILD_JOBS=1。
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const release = process.argv.includes('--release');
const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '..', '..');
const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (.+)$/m)[1].trim();
const args = ['build', '-p', 'lapsit-recorder', '--bin', 'lapsit-recorder'];
if (release) args.push('--release');
execFileSync('cargo', args, { cwd: repo, stdio: 'inherit' });
const ext = host.includes('windows') ? '.exe' : '';
const from = join(repo, 'target', release ? 'release' : 'debug', `lapsit-recorder${ext}`);
const toDir = join(here, '..', 'src-tauri', 'binaries');
mkdirSync(toDir, { recursive: true });
const to = join(toDir, `lapsit-recorder-${host}${ext}`);
copyFileSync(from, to);
console.log(`sidecar: ${to}`);
