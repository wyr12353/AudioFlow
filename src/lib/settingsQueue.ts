export interface SettingsQueueOptions<TSettings extends object> {
  initial: TSettings;
  persist: (next: TSettings) => Promise<TSettings>;
  onStateChange: (next: TSettings) => void;
  onRollback?: (restored: TSettings, err: unknown) => void;
  onError?: (err: unknown) => void;
}

/**
 * Serialized single-flight settings persistence queue with authoritative rollback.
 * Prevents UI/backend divergence when an IPC write fails by retaining the last
 * backend-confirmed snapshot and always applying queued patches atop `committed`.
 */
export class SettingsPersistenceQueue<TSettings extends object> {
  private committed: TSettings;
  private draft: TSettings;
  private pendingPatch: Partial<TSettings> | null = null;
  private inFlight = false;
  private epoch = 0;
  private idleResolvers: Array<() => void> = [];
  private readonly opts: SettingsQueueOptions<TSettings>;

  constructor(opts: SettingsQueueOptions<TSettings>) {
    this.opts = opts;
    this.committed = { ...opts.initial };
    this.draft = { ...opts.initial };
  }

  getCommitted(): TSettings {
    return this.committed;
  }

  getDraft(): TSettings {
    return this.draft;
  }

  /** Replaces both committed and draft with authoritative backend state (boot / backup / reset). */
  hydrate(authoritative: TSettings): void {
    this.epoch += 1;
    this.committed = { ...authoritative };
    this.draft = { ...authoritative };
    this.pendingPatch = null;
    this.opts.onStateChange(this.draft);
  }

  /**
   * Optimistically applies `patch` to UI draft and queues persistence.
   * Pass `deferPersist: true` when the caller must wait for a View Transition snapshot
   * before invoking `flush()`.
   */
  enqueue(patch: Partial<TSettings>, options?: { deferPersist?: boolean }): TSettings {
    this.pendingPatch = this.pendingPatch ? { ...this.pendingPatch, ...patch } : { ...patch };
    this.draft = { ...this.draft, ...patch };
    this.opts.onStateChange(this.draft);
    if (!options?.deferPersist) {
      void this.drain();
    }
    return this.draft;
  }

  /** Triggers persistence if deferred and resolves once all currently queued writes settle. */
  flush(): Promise<void> {
    if (!this.inFlight && this.pendingPatch === null) {
      return Promise.resolve();
    }
    const p = new Promise<void>((resolve) => {
      this.idleResolvers.push(resolve);
    });
    if (!this.inFlight && this.pendingPatch !== null) {
      void this.drain();
    }
    return p;
  }

  private resolveIdleWaiters(): void {
    if (this.inFlight || this.pendingPatch !== null) return;
    const waiters = this.idleResolvers.splice(0, this.idleResolvers.length);
    for (const resolve of waiters) resolve();
  }

  private async drain(): Promise<void> {
    if (this.inFlight) return;
    const patch = this.pendingPatch;
    if (!patch) {
      this.resolveIdleWaiters();
      return;
    }
    this.pendingPatch = null;
    this.inFlight = true;
    const startEpoch = this.epoch;
    const target: TSettings = { ...this.committed, ...patch };

    try {
      const saved = await this.opts.persist(target);
      if (startEpoch !== this.epoch) {
        return;
      }
      this.committed = { ...saved };
      const queued = this.pendingPatch as Partial<TSettings> | null;
      if (queued !== null) {
        this.draft = { ...this.committed, ...queued };
      } else {
        this.draft = { ...this.committed };
      }
      this.opts.onStateChange(this.draft);
    } catch (err) {
      if (startEpoch !== this.epoch) {
        return;
      }
      this.opts.onError?.(err);
      const queued = this.pendingPatch as Partial<TSettings> | null;
      if (queued !== null) {
        // Drop the failed patch cleanly; keep only newer queued edits atop last committed truth
        this.draft = { ...this.committed, ...queued };
        this.opts.onStateChange(this.draft);
      } else {
        this.draft = { ...this.committed };
        this.opts.onStateChange(this.draft);
        this.opts.onRollback?.(this.committed, err);
      }
    } finally {
      this.inFlight = false;
      if (this.pendingPatch !== null) {
        void this.drain();
      } else {
        this.resolveIdleWaiters();
      }
    }
  }
}
