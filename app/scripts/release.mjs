// Signed release build and latest.json for auto-update

import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(fileURLToPath(new URL('..', import.meta.url)));
const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};

const { version } = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
const repo = 'https://github.com/igous36/Lapsit';
const STABLE_FEED = `${repo}/releases/latest/download/latest.json`;
const BETA_FEED = `${repo}/releases/download/beta/latest.json`;
const baseUrl = (opt('--base-url') ?? `${repo}/releases/download/v${version}`).replace(/\/$/, '');
const bundle = join(root, 'src-tauri', 'target', 'release', 'bundle');
const nsisFile = join(bundle, 'nsis', `Lapsit_${version}_x64-setup.exe`);

const run = (cmd, argv, env) => {
  const r = spawnSync(cmd, argv, { cwd: root, env, stdio: 'inherit', shell: process.platform === 'win32' });
  if (r.status !== 0) process.exit(r.status ?? 1);
};

if (!args.includes('--skip-build')) {
  const env = { ...process.env };
  if (!env.TAURI_SIGNING_PRIVATE_KEY) {
    const keyPath = join(homedir(), '.tauri', 'peekit-updater.key');
    if (!existsSync(keyPath)) {
      console.error(`找不到更新签名私钥：没有设 TAURI_SIGNING_PRIVATE_KEY，${keyPath} 也不存在`);
      process.exit(1);
    }
    env.TAURI_SIGNING_PRIVATE_KEY = readFileSync(keyPath, 'utf8').trim();
  }
  env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ??= '';
  env.CARGO_BUILD_JOBS ??= '4';
  const configs = ['--config', 'src-tauri/tauri.updater.conf.json'];
  if (version.includes('-')) {
    const preConf = join(root, 'src-tauri', 'target', 'prerelease.conf.json');
    mkdirSync(dirname(preConf), { recursive: true });
    writeFileSync(preConf, JSON.stringify({ plugins: { updater: { endpoints: [BETA_FEED, STABLE_FEED] } } }));
    configs.push('--config', preConf);
    console.log('测试版：更新地址先查测试版通道');
  }
  console.log(`编录制服务（发布版）…`);
  run('node', ['scripts/sidecar.mjs', '--release'], env);
  console.log(`打包 Lapsit ${version}（带更新签名）…`);
  run('npx', ['tauri', 'build', ...configs], env);
}

function signature(file) {
  const sig = `${file}.sig`;
  if (!existsSync(sig)) {
    console.error(`缺少签名文件 ${sig}：打包时没带私钥？`);
    process.exit(1);
  }
  return readFileSync(sig, 'utf8').trim();
}

const name = (file) => file.split(/[\\/]/).pop();
const nsis = { signature: signature(nsisFile), url: `${baseUrl}/${encodeURIComponent(name(nsisFile))}` };
const notesFile = opt('--notes');
const manifest = {
  version,
  notes: notesFile ? readFileSync(notesFile, 'utf8').trim() : '',
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': nsis,
    'windows-x86_64-nsis': nsis,
  },
};
const out = join(bundle, 'latest.json');
writeFileSync(out, JSON.stringify(manifest, null, 2) + '\n');
console.log(`已生成 ${out}`);
console.log(`上传到 Release v${version}：\n  ${nsisFile}\n  ${out}`);
console.log(`再把 latest.json 传一份到测试版通道：gh release upload beta "${out}" --clobber`);
