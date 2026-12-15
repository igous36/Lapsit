// Auto-update state machine

export type DownloadEvent =
  | { event: 'Started'; data: { contentLength?: number } }
  | { event: 'Progress'; data: { chunkLength: number } }
  | { event: 'Finished' };

export interface UpdateHandle {
  version: string;
  body?: string;
  download(onEvent?: (e: DownloadEvent) => void): Promise<void>;
  install(): Promise<void>;
  close?(): Promise<void>;
}

export type UpdateState =
  | { kind: 'idle' }
  | { kind: 'checking'; manual: boolean }
  | { kind: 'latest' }
  | { kind: 'available'; version: string; notes: string; manual: boolean }
  | { kind: 'downloading'; version: string; got: number; total: number | null }
  | { kind: 'installing'; version: string }
  | { kind: 'failed'; stage: 'check' | 'install'; version: string | null; msg: string };

export interface UpdaterDeps {
  check: () => Promise<UpdateHandle | null>;
  beforeInstall: () => Promise<void>;
  installFailed?: () => Promise<void>;
  restart: () => Promise<void>;
}

export const AUTO_CHECK_DELAY = 5000;
export const AUTO_CHECK_EVERY = 12 * 60 * 60 * 1000;

export function percentOf(got: number, total: number | null): number | null {
  if (!total || total <= 0) return null;
  return Math.max(0, Math.min(100, Math.floor((got / total) * 100)));
}

export function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === 'string') return e;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

export const shouldAnnounce = (s: UpdateState, announced: string | null): boolean =>
  s.kind === 'available' && !s.manual && s.version !== announced;

const ANNOUNCED_KEY = 'lapsit:update-announced';

export function announcedVersion(): string | null {
  try {
    return localStorage.getItem(ANNOUNCED_KEY);
  } catch {
    return null;
  }
}

export function markAnnounced(version: string): void {
  try {
    localStorage.setItem(ANNOUNCED_KEY, version);
  } catch {
  }
}

export class Updater {
  private st: UpdateState = { kind: 'idle' };
  private update: UpdateHandle | null = null;
  private listeners = new Set<(s: UpdateState) => void>();

  constructor(private deps: UpdaterDeps) {}

  get state(): UpdateState {
    return this.st;
  }

  get busy(): boolean {
    const k = this.st.kind;
    return k === 'checking' || k === 'downloading' || k === 'installing';
  }

  subscribe(fn: (s: UpdateState) => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private set(s: UpdateState): void {
    this.st = s;
    for (const fn of this.listeners) fn(s);
  }

  private restingState(): UpdateState {
    const u = this.update;
    return u ? { kind: 'available', version: u.version, notes: u.body ?? '', manual: true } : { kind: 'idle' };
  }

  async check(manual = false): Promise<void> {
    if (this.busy) return;
    if (this.update && !manual) return;
    this.set({ kind: 'checking', manual });
    try {
      const u = await this.deps.check();
      if (this.update && this.update !== u) void this.update.close?.().catch(() => {});
      this.update = u;
      this.set(u ? { kind: 'available', version: u.version, notes: u.body ?? '', manual } : { kind: 'latest' });
    } catch (e) {
      this.set(manual ? { kind: 'failed', stage: 'check', version: null, msg: errorText(e) } : this.restingState());
    }
  }

  async install(dryRun = false): Promise<void> {
    const u = this.update;
    if (!u || this.busy) return;
    const version = u.version;
    let got = 0;
    let total: number | null = null;
    let shown = -1;
    let prepared = false;
    this.set({ kind: 'downloading', version, got, total });
    try {
      await u.download((e) => {
        if (e.event === 'Started') total = e.data.contentLength ?? null;
        else if (e.event === 'Progress') got += e.data.chunkLength;
        else return;
        const mark = percentOf(got, total) ?? Math.floor(got / 262144);
        if (mark === shown) return;
        shown = mark;
        this.set({ kind: 'downloading', version, got, total });
      });
      if (dryRun) {
        this.set(this.restingState());
        return;
      }
      this.set({ kind: 'installing', version });
      await this.deps.beforeInstall();
      prepared = true;
      await u.install();
      await this.deps.restart();
    } catch (e) {
      if (prepared) await this.deps.installFailed?.().catch(() => {});
      this.set({ kind: 'failed', stage: 'install', version, msg: errorText(e) });
    }
  }
}
