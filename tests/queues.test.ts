import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { PeqRamScheduler } from '../src/lib/peqScheduler.ts';
import { SettingsPersistenceQueue } from '../src/lib/settingsQueue.ts';
import { HwControlQueue } from '../src/lib/hwQueue.ts';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (err: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function delay(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

describe('PeqRamScheduler', () => {
  it('enforces single-flight latest-wins coalescing per endpoint', async () => {
    const calls: Array<{ ep: string; gain: number; gen: number; d: Deferred<boolean> }> = [];
    const applied: Array<{ ep: string; gain: number; gen: number }> = [];

    const sched = new PeqRamScheduler<{ gain: number }>({
      debounceMs: 0,
      sendRam: (endpointId, gainDb, _bands, generation) => {
        const d = deferred<boolean>();
        calls.push({ ep: endpointId, gain: gainDb, gen: generation, d });
        return d.promise;
      },
      onApplied: (p) => applied.push({ ep: p.endpointId, gain: p.gainDb, gen: p.generation }),
    });

    const g1 = sched.schedule('ep-a', -1, [{ gain: 1 }], false, 0);
    assert.equal(calls.length, 1);
    assert.equal(calls[0].gen, g1);

    // While g1 is in flight, queue g2 and g3 rapidly; g2 should be coalesced away
    const g2 = sched.schedule('ep-a', -2, [{ gain: 2 }], false, 0);
    const g3 = sched.schedule('ep-a', -3, [{ gain: 3 }], false, 0);
    assert.ok(g2 > g1 && g3 > g2);
    assert.equal(calls.length, 1, 'must stay single-flight while g1 is pending');

    calls[0].d.resolve(true);
    await delay(10);

    // g1 completion must NOT fire onApplied because g3 is newer, and g3 must now be dispatched
    assert.equal(applied.length, 0);
    assert.equal(calls.length, 2);
    assert.equal(calls[1].gen, g3);
    assert.equal(calls[1].gain, -3);

    calls[1].d.resolve(true);
    await delay(10);

    assert.equal(applied.length, 1);
    assert.deepEqual(applied[0], { ep: 'ep-a', gain: -3, gen: g3 });
    sched.dispose();
  });

  it('invalidates only the targeted endpoint, cancels pending, and notifies backend', async () => {
    const calls: Array<{ ep: string; gen: number; d: Deferred<boolean> }> = [];
    const applied: string[] = [];
    const errors: string[] = [];
    const invalidatedBackend: string[] = [];

    const sched = new PeqRamScheduler<number>({
      debounceMs: 25,
      sendRam: (endpointId, _gain, _bands, generation) => {
        const d = deferred<boolean>();
        calls.push({ ep: endpointId, gen: generation, d });
        return d.promise;
      },
      onApplied: (p) => applied.push(`${p.endpointId}:${p.generation}`),
      onError: (ep) => errors.push(ep),
      onInvalidateBackend: (ep) => invalidatedBackend.push(ep),
    });

    // ep-a in-flight + ep-a debounced follow-up, ep-b in-flight
    sched.schedule('ep-a', -1, [1], false, 0);
    sched.schedule('ep-a', -2, [2], false, 20);
    sched.schedule('ep-b', -4, [4], false, 0);
    assert.equal(calls.length, 2);

    // Invalidate ep-a while both are in flight (e.g., switching device or saving flash)
    sched.invalidate('ep-a', true);
    assert.deepEqual(invalidatedBackend, ['ep-a']);

    // Resolving stale ep-a or rejecting it must NOT fire onApplied/onError or dispatch the cancelled g2
    calls[0].d.reject(new Error('stale failure'));
    calls[1].d.resolve(true);
    await delay(40);

    assert.deepEqual(errors, []);
    assert.deepEqual(applied, ['ep-b:1']);
    assert.equal(calls.length, 2, 'cancelled ep-a follow-up must never be dispatched');
    sched.dispose();
  });
});

describe('SettingsPersistenceQueue', () => {
  interface FakeSettings {
    theme: 'light' | 'dark';
    language: string;
    autostart: boolean;
  }

  it('rolls back failed writes to committed state and bases later patches on committed', async () => {
    const initial: FakeSettings = { theme: 'dark', language: 'zh-CN', autostart: false };
    const observed: FakeSettings[] = [];
    const rollbacks: FakeSettings[] = [];
    const persistedInputs: FakeSettings[] = [];
    let shouldFail = true;

    const queue = new SettingsPersistenceQueue<FakeSettings>({
      initial,
      persist: async (next) => {
        persistedInputs.push({ ...next });
        if (shouldFail) {
          throw new Error('disk full');
        }
        return { ...next };
      },
      onStateChange: (s) => observed.push({ ...s }),
      onRollback: (s) => rollbacks.push({ ...s }),
    });

    queue.enqueue({ autostart: true });
    await queue.flush();

    assert.equal(rollbacks.length, 1);
    assert.deepEqual(queue.getCommitted(), initial);
    assert.deepEqual(queue.getDraft(), initial);

    // Subsequent edit must NOT carry over the failed autostart: true
    shouldFail = false;
    queue.enqueue({ language: 'en-US' });
    await queue.flush();

    assert.deepEqual(persistedInputs[1], { theme: 'dark', language: 'en-US', autostart: false });
    assert.deepEqual(queue.getCommitted(), { theme: 'dark', language: 'en-US', autostart: false });
  });

  it('coalesces concurrent edits and drops a failed first write while keeping newer edits', async () => {
    const initial: FakeSettings = { theme: 'dark', language: 'zh-CN', autostart: false };
    const calls: Array<{ target: FakeSettings; d: Deferred<FakeSettings> }> = [];

    const queue = new SettingsPersistenceQueue<FakeSettings>({
      initial,
      persist: (next) => {
        const d = deferred<FakeSettings>();
        calls.push({ target: { ...next }, d });
        return d.promise;
      },
      onStateChange: () => {},
    });

    // First write starts immediately
    queue.enqueue({ autostart: true });
    // While first write is in flight, two more patches arrive
    queue.enqueue({ theme: 'light' });
    queue.enqueue({ language: 'ja-JP' });
    assert.equal(calls.length, 1);

    // First write fails; second write must contain theme+language atop committed (autostart: false)
    calls[0].d.reject(new Error('registry denied'));
    await delay(10);

    assert.equal(calls.length, 2);
    assert.deepEqual(calls[1].target, { theme: 'light', language: 'ja-JP', autostart: false });

    calls[1].d.resolve(calls[1].target);
    await queue.flush();
    assert.deepEqual(queue.getCommitted(), { theme: 'light', language: 'ja-JP', autostart: false });
  });

  it('supports deferPersist + flush for animated theme toggles and ignores stale writes after hydrate', async () => {
    const initial: FakeSettings = { theme: 'dark', language: 'zh-CN', autostart: false };
    const calls: Array<{ target: FakeSettings; d: Deferred<FakeSettings> }> = [];

    const queue = new SettingsPersistenceQueue<FakeSettings>({
      initial,
      persist: (next) => {
        const d = deferred<FakeSettings>();
        calls.push({ target: { ...next }, d });
        return d.promise;
      },
      onStateChange: () => {},
    });

    queue.enqueue({ theme: 'light' }, { deferPersist: true });
    assert.equal(calls.length, 0, 'deferred persist must wait for explicit flush()');
    assert.equal(queue.getDraft().theme, 'light');

    const flushPromise = queue.flush();
    assert.equal(calls.length, 1);

    // Authoritative backup hydrate arrives while flush is in flight
    const restored: FakeSettings = { theme: 'dark', language: 'de-DE', autostart: true };
    queue.hydrate(restored);

    // Even when the stale light-theme persist finishes, committed state must remain restored
    calls[0].d.resolve({ theme: 'light', language: 'zh-CN', autostart: false });
    await flushPromise;
    assert.deepEqual(queue.getCommitted(), restored);
    assert.deepEqual(queue.getDraft(), restored);
  });
});

describe('HwControlQueue', () => {
  interface FakeHw {
    gain: 'low' | 'high';
    led: boolean;
  }

  it('isolates pending debounced writes across endpoints so switching devices never drops writes', async () => {
    const sent: Array<{ endpointId: string; hw: FakeHw; ledTurnedOn: boolean; reloadsAll: boolean }> = [];
    const savingStates: boolean[] = [];

    const queue = new HwControlQueue<FakeHw>({
      send: async (item) => {
        sent.push(item);
      },
      onSavingChange: (s) => savingStates.push(s),
    });

    // Queue debounced write on Device A, then switch to Device B and modify B
    queue.enqueue(
      { endpointId: 'dev-a', hw: { gain: 'high', led: true }, ledTurnedOn: true, reloadsAll: false },
      40,
    );
    queue.enqueue(
      { endpointId: 'dev-b', hw: { gain: 'low', led: false }, ledTurnedOn: false, reloadsAll: true },
      40,
    );

    assert.equal(queue.hasPending('dev-a'), true);
    assert.equal(queue.hasPending('dev-b'), true);

    // Flushing only dev-a dispatches dev-a immediately while leaving dev-b debounced
    queue.flushEndpoint('dev-a');
    await delay(10);
    assert.equal(sent.length, 1);
    assert.equal(sent[0].endpointId, 'dev-a');
    assert.equal(queue.hasPending('dev-b'), true);

    // Wait for dev-b debounce to fire naturally
    await delay(50);
    assert.equal(sent.length, 2);
    assert.equal(sent[1].endpointId, 'dev-b');
    assert.equal(queue.hasPending(), false);
    assert.equal(savingStates[0], true);
    assert.equal(savingStates[savingStates.length - 1], false);
    queue.dispose();
  });

  it('coalesces rapid edits on the same endpoint while preserving ledTurnedOn and reloadsAll flags', async () => {
    const sent: Array<{ endpointId: string; hw: FakeHw; ledTurnedOn: boolean; reloadsAll: boolean }> = [];
    const queue = new HwControlQueue<FakeHw>({
      send: async (item) => {
        sent.push(item);
      },
    });

    queue.enqueue(
      { endpointId: 'dev-a', hw: { gain: 'low', led: true }, ledTurnedOn: true, reloadsAll: false },
      30,
    );
    queue.enqueue(
      { endpointId: 'dev-a', hw: { gain: 'high', led: true }, ledTurnedOn: false, reloadsAll: true },
      30,
    );

    await delay(50);
    assert.equal(sent.length, 1);
    assert.deepEqual(sent[0], {
      endpointId: 'dev-a',
      hw: { gain: 'high', led: true },
      ledTurnedOn: true,
      reloadsAll: true,
    });
    queue.dispose();
  });
});
