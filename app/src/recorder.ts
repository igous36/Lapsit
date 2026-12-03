// 录制服务的状态：后端订阅事件推过来，这里存一份，各页面订阅。

import { api, listen, type Snapshot, type Status } from './api';

type Fn = (s: Snapshot) => void;

let snap: Snapshot = { running: false, status: null };
/** 收到状态的本地时间：录制中时活跃时长按这个往前走 */
let receivedAt = Date.now();
const subs = new Set<Fn>();

function set(s: Snapshot): void {
  snap = s;
  receivedAt = Date.now();
  subs.forEach((f) => f(snap));
}

export async function initRecorder(): Promise<void> {
  await listen<Snapshot>('recorder', set);
  // 存帧时只更新帧数，不重算其他
  await listen<{ seq: number; thumb: string; artworkId: string }>('frame-saved', (p) => {
    if (snap.status) {
      snap.status.frames = Math.max(snap.status.frames, p.seq);
      subs.forEach((f) => f(snap));
    }
    frameSubs.forEach((f) => f(p.thumb, p.artworkId));
  });
  set(await api.snapshot());
}

const frameSubs = new Set<(thumb: string, artworkId: string) => void>();
export function onFrameSaved(fn: (thumb: string, artworkId: string) => void): () => void {
  frameSubs.add(fn);
  return () => frameSubs.delete(fn);
}

export function subscribe(fn: Fn): () => void {
  subs.add(fn);
  fn(snap);
  return () => subs.delete(fn);
}

export function current(): Snapshot {
  return snap;
}

/** 现在的活跃时长（录制中时按本地时钟往前推） */
export function liveActiveMs(s: Status | null = snap.status): number {
  if (!s) return 0;
  if (s.state.kind === 'recording') return s.active_ms + (Date.now() - receivedAt);
  return s.active_ms;
}

export function isRecording(id: string): boolean {
  const s = snap.status;
  return !!s && s.state.kind !== 'idle' && s.artwork?.id === id;
}
