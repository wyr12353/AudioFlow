export interface HwWriteItem<THw> {
  endpointId: string;
  hw: THw;
  ledTurnedOn: boolean;
  reloadsAll: boolean;
}

export interface HwControlQueueOptions<THw> {
  send: (item: HwWriteItem<THw>) => Promise<void>;
  onSavingChange?: (saving: boolean) => void;
}

interface HwEndpointBucket<THw> {
  timer: ReturnType<typeof setTimeout> | null;
  inFlight: boolean;
  pending: HwWriteItem<THw> | null;
}

/**
 * Per-endpoint bucketed debounce + single-flight write queue for hardware DAC controls.
 * Isolates pending writes per endpoint so switching devices or concurrent slider drags
 * on Device B never overwrite or drop an unflushed pending write for Device A.
 */
export class HwControlQueue<THw> {
  private readonly buckets = new Map<string, HwEndpointBucket<THw>>();
  private readonly opts: HwControlQueueOptions<THw>;
  private activeInFlight = 0;

  constructor(opts: HwControlQueueOptions<THw>) {
    this.opts = opts;
  }

  private bucketFor(endpointId: string): HwEndpointBucket<THw> {
    let b = this.buckets.get(endpointId);
    if (!b) {
      b = { timer: null, inFlight: false, pending: null };
      this.buckets.set(endpointId, b);
    }
    return b;
  }

  enqueue(item: HwWriteItem<THw>, debounceMs: number): void {
    const b = this.bucketFor(item.endpointId);
    const prev = b.pending;
    b.pending = {
      endpointId: item.endpointId,
      hw: item.hw,
      ledTurnedOn: item.ledTurnedOn || Boolean(prev?.ledTurnedOn),
      reloadsAll: item.reloadsAll || Boolean(prev?.reloadsAll),
    };

    if (b.timer !== null) {
      clearTimeout(b.timer);
      b.timer = null;
    }

    if (!b.inFlight) {
      if (debounceMs <= 0) {
        void this.drain(item.endpointId);
      } else {
        b.timer = setTimeout(() => {
          b.timer = null;
          void this.drain(item.endpointId);
        }, debounceMs);
      }
    }
  }

  /** Immediately dispatches any scheduled debounced write for the given endpoint. */
  flushEndpoint(endpointId: string): void {
    const b = this.buckets.get(endpointId);
    if (!b) return;
    if (b.timer !== null) {
      clearTimeout(b.timer);
      b.timer = null;
      void this.drain(endpointId);
    }
  }

  flushAll(): void {
    for (const endpointId of this.buckets.keys()) {
      this.flushEndpoint(endpointId);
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

  hasQueuedWrite(endpointId: string): boolean {
    const b = this.buckets.get(endpointId);
    return Boolean(b && b.pending !== null);
  }

  dispose(): void {
    for (const b of this.buckets.values()) {
      if (b.timer !== null) {
        clearTimeout(b.timer);
        b.timer = null;
      }
      b.pending = null;
    }
  }

  private async drain(endpointId: string): Promise<void> {
    const b = this.buckets.get(endpointId);
    if (!b || b.inFlight) return;
    const next = b.pending;
    if (!next) return;
    b.pending = null;

    b.inFlight = true;
    if (this.activeInFlight === 0) {
      this.opts.onSavingChange?.(true);
    }
    this.activeInFlight += 1;

    try {
      await this.opts.send(next);
    } finally {
      b.inFlight = false;
      this.activeInFlight -= 1;
      if (b.pending !== null) {
        void this.drain(endpointId);
      }
      if (this.activeInFlight === 0 && !this.hasAnyInFlight()) {
        this.opts.onSavingChange?.(false);
      }
    }
  }

  private hasAnyInFlight(): boolean {
    for (const b of this.buckets.values()) {
      if (b.inFlight) return true;
    }
    return false;
  }
}
