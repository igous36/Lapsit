// 数字、时长、大小、日期的显示格式。

/** 活跃时长：1:02:03 或 12:03 */
export function duration(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const mm = String(m).padStart(h > 0 ? 2 : 1, '0');
  return h > 0 ? `${h}:${mm}:${String(sec).padStart(2, '0')}` : `${mm}:${String(sec).padStart(2, '0')}`;
}

/** 较长的时长用中文单位：2 小时 15 分、45 分、30 秒 */
export function durationWords(ms: number): string {
  const min = Math.floor(ms / 60000);
  if (min < 1) return `${Math.max(0, Math.round(ms / 1000))} 秒`;
  const h = Math.floor(min / 60);
  const m = min % 60;
  if (h === 0) return `${m} 分`;
  return m === 0 ? `${h} 小时` : `${h} 小时 ${m} 分`;
}

/** 秒数（导出片长）：30 秒、1 分 05 秒 */
export function seconds(s: number): string {
  if (s < 60) return `${s.toFixed(s < 10 && s % 1 !== 0 ? 1 : 0)} 秒`;
  const m = Math.floor(s / 60);
  return `${m} 分 ${String(Math.round(s % 60)).padStart(2, '0')} 秒`;
}

export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

export function count(n: number): string {
  return n.toLocaleString('en-US');
}

const pad = (n: number) => String(n).padStart(2, '0');

/** 2026-12-03 14:05 */
export function dateTime(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 今天 14:05、昨天 09:30、12-01、2025-11-30 */
export function relativeDay(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const today = new Date(now);
  today.setHours(0, 0, 0, 0);
  const day = new Date(ms);
  day.setHours(0, 0, 0, 0);
  const diff = Math.round((today.getTime() - day.getTime()) / 86400000);
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (diff === 0) return `今天 ${hm}`;
  if (diff === 1) return `昨天 ${hm}`;
  if (d.getFullYear() === today.getFullYear()) return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** 进程名去掉 .exe，常见软件给个好认的名字 */
export function appName(process: string | null | undefined): string {
  if (!process) return '';
  const known: Record<string, string> = {
    'photoshop.exe': 'Photoshop',
    'sai2.exe': 'SAI 2',
    'sai.exe': 'SAI',
    'clipstudiopaint.exe': 'Clip Studio Paint',
    'krita.exe': 'Krita',
  };
  return known[process.toLowerCase()] ?? process.replace(/\.exe$/i, '');
}

export function sourceName(source: string | null | undefined): string {
  if (!source) return '';
  if (source === 'window') return '窗口录制';
  if (source === 'sai-canvas') return '画布（SAI 内存读取）';
  if (source === 'krita-plugin') return '画布（Krita 插件）';
  return '画布（Photoshop 插件）';
}
