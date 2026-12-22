// Observation next to H4: `docker pause` instead of `docker stop` (hardening checks, third bullet
// under "Expected findings"). A paused database keeps its connections open and never answers, so the pool may hold dead
// connections until TCP gives up. This script does not judge; it prints what the clients and `/health` see, and ends
// with OBSERVATION. It pauses and unpauses the container named by PG_CONTAINER, and unpauses it also after a failure.
//
// Settings: H4P_PAUSE (seconds paused, default 40), H4_RATE (default 20).

import { execFileSync } from 'node:child_process';
import { ensureBuilt, createDb, freePorts, Stack, seedProducts, startLoad, request, summarise, ms, now, sleep, run, onCleanup, Report, main, PG_CONTAINER } from './lib.mjs';

/** Seconds that the database stays paused. */
const PAUSE = Number(process.env.H4P_PAUSE ?? 40);
/** Requests per second. */
const RATE = Number(process.env.H4_RATE ?? 20);

/** Runs the observation and returns the exit code. */
async function check() {
  const report = new Report('H4-pause database paused');
  ensureBuilt();
  const [http, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h4p');
  const stack = new Stack({ name: 'h4p', databaseUrl, ports: [http, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h4p', 50);
  onCleanup(() => {
    try {
      execFileSync('docker', ['unpause', PG_CONTAINER], { stdio: 'ignore', timeout: 30000 });
    } catch {
      // It was not paused.
    }
  });

  const health = [];
  let healthOn = true;
  const healthLoop = (async () => {
    while (healthOn) {
      const r = await request({ port: http, path: '/health', timeout: 8000 });
      health.push({ at: now(), status: r.status, error: r.error, latency: r.ms });
      await sleep(Math.max(0, 1000 - r.ms));
    }
  })();
  const load = startLoad({ port: http, rate: RATE, make: () => ({ path: '/products?limit=20' }), timeout: 60000 });
  await sleep(6000);
  await run('docker', ['pause', PG_CONTAINER]);
  const pausedAt = now();
  await sleep(PAUSE * 1000);
  await run('docker', ['unpause', PG_CONTAINER]);
  const unpausedAt = now();
  await sleep(30000);
  load.stop();
  healthOn = false;
  const results = await load.done;
  await healthLoop;

  const buckets = new Map();
  for (const r of results) {
    const key = Math.floor((r.planned + load.t0 - pausedAt) / 5000) * 5;
    const row = buckets.get(key) ?? { n: 0, lat: [], status: {} };
    row.n += 1;
    row.lat.push(r.latency);
    const status = r.error ? `err:${r.error}` : String(r.status);
    row.status[status] = (row.status[status] ?? 0) + 1;
    buckets.set(key, row);
  }
  for (const key of [...buckets.keys()].sort((a, b) => a - b)) {
    const row = buckets.get(key);
    const s = summarise(row.lat.map((latency) => ({ latency })));
    report.info(`t${key >= 0 ? '+' : ''}${key} s (5 s bucket): ${JSON.stringify(row.status)} p50 ${ms(s.p50)} max ${ms(s.max)}`);
  }
  const paused = health.filter((h) => h.at >= pausedAt && h.at < unpausedAt);
  report.info(`/health while paused: ${JSON.stringify(summarise(paused.map((h) => ({ status: h.status, error: h.error, latency: h.latency }))).byStatus)}, max latency ${ms(Math.max(...paused.map((h) => h.latency)))}`);
  const recovered = results.find((r) => r.planned + r.latency + load.t0 >= unpausedAt && r.status === 200 && r.planned + load.t0 >= unpausedAt);
  report.info(`first 200 for a request planned after the unpause: ${recovered ? ((recovered.planned + load.t0 + recovered.latency - unpausedAt) / 1000).toFixed(2) + ' s after it' : 'none'}`);
  const afterwards = results.filter((r) => r.planned + load.t0 >= unpausedAt + 15000);
  report.info(`from 15 s after the unpause on: ${afterwards.filter((r) => r.status === 200).length} of ${afterwards.length} are 200`);
  await stack.shop.terminate();
  await stack.fulfilment.terminate();
  console.log('H4-pause: OBSERVATION');
  return 0;
}

main(check);
