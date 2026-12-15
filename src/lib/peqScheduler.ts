export interface PeqRamPayload<TBand> {
  endpointId: string;
  gainDb: number;
  bands: TBand[];
  generation: number;
  instantCommit: boolean;
}

export interface PeqRamSchedulerOptions<TBand> {
  debounceMs?: number;
  isBlocked?: (endpointId: string) => boolean;
  sendRam: (
    endpointId: string,
    gainDb: number,
    bands: TBand[],
    generation: number,
  ) => Promise<boolean>;
  onApplied?: (payload: PeqRamPayload<TBand>) => void;
  onError?: (endpointId: string, err: unknown) => void;
  onInvalidateBackend?: (endpointId: string) => void;
}

interface EndpointBucket<TBand> {
  generation: number;
  epoch: number;
  inFlight: boolean;
  timer: ReturnType<typeof setTimeout> | null;
  pending: {
    gainDb: number;
    bands: TBand[];
    generation: number;
    epoch: number;
    instantCommit: boolean;
  } | null;
}

/**
 * Per-endpoint single-flight latest-wins scheduler for live PEQ RAM preview writes.
 * Ensures at most one in-flight IPC per endpoint, coalesces rapid drags to the newest
 * curve, and invalidates stale writes via monotonic generation + epoch counters.
 */
export class PeqRamScheduler<TBand> {
  private readonly buckets = new Map<string, EndpointBucket<TBand>>();
  private readonly debounceMs: number;
  private readonly opts: PeqRamSchedulerOptions<TBand>;

  constructor(opts: PeqRamSchedulerOptions<TBand>) {
    this.opts = opts;
    this.debounceMs = opts.debounceMs ?? 160;
  }

  private bucketFor(endpointId: string): EndpointBucket<TBand> {
    let b = this.buckets.get(endpointId);
    if (!b) {
      b = { generation: 0, epoch: 0, inFlight: false, timer: null, pending: null };
      this.buckets.set(endpointId, b);
    }
    return b;
  }

  schedule(
    endpointId: string,
    gainDb: number,
    bands: TBand[],
    instantCommit = false,
    debounceMs = this.debounceMs,
  ): number {
    const b = this.bucketFor(endpointId);
    const generation = ++b.generation;
    b.pending = {
      gainDb,
      bands: structuredClone(bands),
      generation,
      epoch: b.epoch,
      instantCommit,
    };

    if (b.timer !== null) {
      clearTimeout(b.timer);
      b.timer = null;
    }

    if (!b.inFlight) {
      if (debounceMs <= 0) {
        void this.drain(endpointId);
      } else {
        b.timer = setTimeout(() => {
          b.timer = null;
          void this.drain(endpointId);
        }, debounceMs);
      }
    }
    return generation;
  }

  invalidate(endpointId: string, notifyBackend = true): void {
    const b = this.bucketFor(endpointId);
    if (b.timer !== null) {
      clearTimeout(b.timer);
      b.timer = null;
    }
    b.pending = null;
    b.epoch += 1;
    if (notifyBackend) {
      this.opts.onInvalidateBackend?.(endpointId);
    }
  }

  invalidateAll(notifyBackend = false): void {
    for (const endpointId of this.buckets.keys()) {
      this.invalidate(endpointId, notifyBackend);
    }
  }

  hasPending(endpointId?: string): boolean {
    if (endpointId !== undefined) {
      const b = this.buckets.get(endpointId);
      return Boolean(b && (b.inFlight || b.pending !== null || b.timer !== null));
    }
    for (const b of this.buckets.values()) {
      if (b.inFlight || b.pending !== null || b.timer !== null) return true;
    }
    return false;
  }

  dispose(): void {
    for (const b of this.buckets.values()) {
      if (b.timer !== null) {
        clearTimeout(b.timer);
        b.timer = null;
      }
      b.pending = null;
      b.epoch += 1;
    }
  }

  private async drain(endpointId: string): Promise<void> {
    const b = this.buckets.get(endpointId);
    if (!b || b.inFlight) return;
    const next = b.pending;
    if (!next) return;
    b.pending = null;

    if (next.epoch !== b.epoch || this.opts.isBlocked?.(endpointId)) {
      return;
    }

    b.inFlight = true;
    try {
      const applied = await this.opts.sendRam(
        endpointId,
        next.gainDb,
        next.bands,
        next.generation,
      );
      const stillCurrent =
        applied && next.epoch === b.epoch && next.generation === b.generation && b.pending === null;
      if (stillCurrent) {
        this.opts.onApplied?.({
          endpointId,
          gainDb: next.gainDb,
          bands: next.bands,
          generation: next.generation,
          instantCommit: next.instantCommit,
        });
      }
    } catch (err) {
      if (next.epoch === b.epoch && next.generation === b.generation) {
        this.opts.onError?.(endpointId, err);
      }
    } finally {
      b.inFlight = false;
      const queued = b.pending as EndpointBucket<TBand>['pending'];
      if (queued !== null && queued.epoch === b.epoch) {
        void this.drain(endpointId);
      }
    }
  }
}
