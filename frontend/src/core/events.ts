import type { ServerEvent } from './types';

export type StreamState = 'connecting' | 'open' | 'closed';

/** Exponential reconnect backoff: 500ms doubling to 30s, with up to 25% jitter. */
export function nextBackoffDelay(attempt: number, random: () => number = Math.random): number {
  const safeAttempt = Math.max(0, Math.min(Math.floor(attempt), 16));
  const base = Math.min(30_000, 500 * 2 ** safeAttempt);
  const jitter = base * 0.25 * Math.min(1, Math.max(0, random()));
  return Math.round(Math.min(30_000, base + jitter));
}

function isString(v: unknown): v is string {
  return typeof v === 'string';
}

/** Validates a raw WebSocket frame against the event contract. */
export function parseServerEvent(raw: string): ServerEvent | null {
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!data || typeof data !== 'object') return null;
  const e = data as Record<string, unknown>;
  switch (e.type) {
    case 'job_started':
      if (!isString(e.jobId)) return null;
      return {
        type: 'job_started',
        jobId: e.jobId,
        title: isString(e.title) ? e.title : e.jobId,
        startedAt: isString(e.startedAt) ? e.startedAt : new Date().toISOString(),
      };
    case 'job_progress':
      if (!isString(e.jobId)) return null;
      return {
        type: 'job_progress',
        jobId: e.jobId,
        percent: typeof e.percent === 'number' && Number.isFinite(e.percent) ? e.percent : null,
        message: isString(e.message) ? e.message : '',
        step: typeof e.step === 'number' ? e.step : undefined,
        totalSteps: typeof e.totalSteps === 'number' ? e.totalSteps : undefined,
      };
    case 'job_log': {
      const level = e.level === 'warn' || e.level === 'error' || e.level === 'debug' ? e.level : 'info';
      return {
        type: 'job_log',
        jobId: isString(e.jobId) ? e.jobId : null,
        level,
        message: isString(e.message) ? e.message : '',
        timestamp: isString(e.timestamp) ? e.timestamp : new Date().toISOString(),
      };
    }
    case 'job_finished': {
      if (!isString(e.jobId)) return null;
      const status = e.status === 'failed' || e.status === 'canceled' ? e.status : 'completed';
      return {
        type: 'job_finished',
        jobId: e.jobId,
        status,
        durationMs: typeof e.durationMs === 'number' ? e.durationMs : 0,
        error: isString(e.error) ? e.error : undefined,
      };
    }
    case 'workspace_changed':
      return { type: 'workspace_changed', project: isString(e.project) ? e.project : null };
    case 'resync':
      return {
        type: 'resync',
        skipped: typeof e.skipped === 'number' && Number.isFinite(e.skipped) && e.skipped >= 0 ? Math.floor(e.skipped) : 0,
      };
    default:
      return null;
  }
}

export interface EventStreamHandlers {
  onEvent: (event: ServerEvent) => void;
  onState: (state: StreamState) => void;
}

export type SocketFactory = (url: string) => WebSocket;

/** Auto-reconnecting client for WebSocket /ws/events. */
export class EventStream {
  private socket: WebSocket | null = null;
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = true;
  private state: StreamState = 'closed';

  constructor(
    private readonly url: string,
    private readonly handlers: EventStreamHandlers,
    private readonly factory: SocketFactory = (u) => new WebSocket(u),
  ) {}

  start(): void {
    if (!this.stopped) return;
    this.stopped = false;
    if (typeof window !== 'undefined') {
      window.addEventListener('online', this.reconnectNow);
      document.addEventListener('visibilitychange', this.onVisibility);
    }
    this.connect();
  }

  stop(): void {
    this.stopped = true;
    this.clearTimer();
    if (typeof window !== 'undefined') {
      window.removeEventListener('online', this.reconnectNow);
      document.removeEventListener('visibilitychange', this.onVisibility);
    }
    this.socket?.close();
    this.socket = null;
    this.setState('closed');
  }

  get current(): StreamState {
    return this.state;
  }

  private readonly onVisibility = (): void => {
    if (!document.hidden && this.state === 'closed') this.reconnectNow();
  };

  private readonly reconnectNow = (): void => {
    if (this.stopped || this.state !== 'closed') return;
    this.clearTimer();
    this.attempt = 0;
    this.connect();
  };

  private connect(): void {
    if (this.stopped) return;
    this.setState('connecting');
    let socket: WebSocket;
    try {
      socket = this.factory(this.url);
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.socket = socket;
    socket.addEventListener('open', () => {
      if (this.socket !== socket) return;
      this.attempt = 0;
      this.setState('open');
    });
    socket.addEventListener('message', (ev: MessageEvent) => {
      if (typeof ev.data !== 'string') return;
      const event = parseServerEvent(ev.data);
      if (event) this.handlers.onEvent(event);
    });
    socket.addEventListener('close', () => {
      if (this.socket !== socket) return;
      this.socket = null;
      this.scheduleReconnect();
    });
    socket.addEventListener('error', () => {
      /* close follows error; reconnect is scheduled there */
    });
  }

  private scheduleReconnect(): void {
    this.setState('closed');
    if (this.stopped) return;
    this.clearTimer();
    const delay = nextBackoffDelay(this.attempt);
    this.attempt += 1;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.connect();
    }, delay);
  }

  private clearTimer(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }

  private setState(state: StreamState): void {
    if (this.state === state) return;
    this.state = state;
    this.handlers.onState(state);
  }
}
