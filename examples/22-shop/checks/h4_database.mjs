// H4 (the database goes away and returns) of the hardening checks: see README.md.
//
// `GET /products` at 50 per second; `docker stop -t 1` on the PostgreSQL container, 20 seconds away, `docker start`.
// Passed when each answer arrives within 3 seconds; the answer is 503 while the database is away and `/health` agrees;
// 200 comes back within 10 seconds after PostgreSQL accepts connections, without a restart of the shop; the RSS of the
// shop returns to its level.
//
// This check stops and starts the container named by PG_CONTAINER (default pravel-shop-db), and nothing else. The
// container must have been made without `--rm`. It is started again at the end, also after a failure.
//
// Settings: H4_AWAY (seconds away, default 20), H4_RATE (default 50).

import { execFileSync } from 'node:child_process';
import { ensureBuilt, createDb, freePorts, Stack, seedProducts, startLoad, request, summarise, ms, mean, now, sleep, run, waitFor, onCleanup, sampleRss, Report, main, PG_CONTAINER } from './lib.mjs';

/** Number of products in the catalogue of this check. */
const PRODUCTS = 100;
/** Seconds that the database stays away. */
const AWAY = Number(process.env.H4_AWAY ?? 20);
/** Requests per second. */
const RATE = Number(process.env.H4_RATE ?? 50);

/** Returns true when PostgreSQL in the container accepts connections. */
async function pgReady() {
  try {
    await run('docker', ['exec', PG_CONTAINER, 'pg_isready', '-U', 'postgres', '-q']);
    return true;
  } catch {
    return false;
  }
}

/** Runs the check and returns the exit code. */
async function check() {
  const report = new Report('H4 database goes away and returns');
  ensureBuilt();
  const autoRemove = (await run('docker', ['inspect', PG_CONTAINER, '--format', '{{.HostConfig.AutoRemove}}'])).trim();
  if (autoRemove !== 'false') throw new Error(`container ${PG_CONTAINER} was made with --rm; stopping it would delete it`);
  const [http, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h4');
  const stack = new Stack({ name: 'h4', databaseUrl, ports: [http, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h4', PRODUCTS);

  // Whatever happens, the container runs again at the end.
  onCleanup(() => {
    try {
      execFileSync('docker', ['start', PG_CONTAINER], { stdio: 'ignore', timeout: 30000 });
    } catch {
      // Nothing more can be done here.
    }
  });

  const rss = sampleRss(() => ({ shop: stack.shop.pid }), 2000);
  const health = [];
  let healthOn = true;
  const healthLoop = (async () => {
    const t0 = now();
    while (healthOn) {
      const r = await request({ port: http, path: '/health', timeout: 5000 });
      health.push({ at: now(), status: r.status, error: r.error, latency: r.ms });
      await sleep(Math.max(0, 1000 - r.ms));
    }
    return t0;
  })();

  const load = startLoad({ port: http, rate: RATE, make: () => ({ path: '/products?limit=20' }), timeout: 15000 });
  await sleep(8000);
  const before = now();
  await run('docker', ['stop', '-t', '1', PG_CONTAINER]);
  const stoppedAt = now();
  report.info(`docker stop returned after ${((stoppedAt - before) / 1000).toFixed(1)} s`);
  await sleep(AWAY * 1000);
  const startIssued = now();
  await run('docker', ['start', PG_CONTAINER]);
  const startReturned = now();
  const ready = await waitFor(pgReady, 60000, 100);
  const readyAt = now();
  report.info(`docker start returned after ${((startReturned - startIssued) / 1000).toFixed(1)} s, pg_isready true after ${((readyAt - startIssued) / 1000).toFixed(1)} s`);
  const recovery = await waitFor(async () => {
    const r = load.results.filter((x) => x.planned + load.t0 >= readyAt);
    return r.find((x) => x.status === 200) ?? null;
  }, 30000, 100);
  const recoveredAfter = recovery ? (recovery.planned + load.t0 + recovery.latency - readyAt) / 1000 : Number.NaN;
  await sleep(25000);
  load.stop();
  healthOn = false;
  const results = await load.done;
  await healthLoop;
  await rss.stop();
  void ready;

  // Timeline: status counts in 2-second buckets, relative to the moment docker stop returned.
  const bucket = (r) => Math.floor((r.planned + load.t0 - stoppedAt) / 2000) * 2;
  const buckets = new Map();
  for (const r of results) {
    const key = bucket(r);
    const row = buckets.get(key) ?? {};
    const status = r.error ? `err:${r.error}` : String(r.status);
    row[status] = (row[status] ?? 0) + 1;
    buckets.set(key, row);
  }
  for (const key of [...buckets.keys()].sort((a, b) => a - b)) {
    if (key >= -4 && key <= AWAY + 24) report.info(`t${key >= 0 ? '+' : ''}${key} s: ${JSON.stringify(buckets.get(key))}`);
  }

  const summary = summarise(results);
  report.criterion('H4 each answer arrives within 3 s', summary.max <= 3000 && results.every((r) => !r.error), `max ${ms(summary.max)} (from the planned start), p99 ${ms(summary.p99)}, ${results.filter((r) => r.error).length} failed connections`);

  // A request counts as "away" when it was planned after the stop and had its answer before the start: one that was
  // waiting for a connection (up to 2 s) when the database came back may legitimately be answered 200.
  const away = results.filter((r) => r.planned + load.t0 >= stoppedAt + 1000 && r.planned + load.t0 + r.latency < startIssued);
  const notUnavailable = away.filter((r) => r.status !== 503);
  report.criterion('H4 503 while the database is away (first second after the stop excluded)', away.length > 0 && notUnavailable.length === 0, `${away.length - notUnavailable.length} of ${away.length} requests were 503; others ${JSON.stringify(summarise(notUnavailable).byStatus)}`);
  const firstSecond = results.filter((r) => r.planned + load.t0 >= stoppedAt && r.planned + load.t0 < stoppedAt + 1000);
  report.info(`first second after the stop: ${JSON.stringify(summarise(firstSecond).byStatus)}`);
  const unavailableBodies = [...new Set(away.map((r) => r.body))].slice(0, 2);
  const lateOk = results.filter((r) => r.status === 200 && r.planned + load.t0 < startIssued && r.planned + load.t0 + r.latency >= startIssued);
  report.info(`${lateOk.length} requests planned before the start were answered 200 after it (they were waiting for a connection)`);
  report.info(`body of the 503: ${unavailableBodies.join(' | ')}`);

  const healthAway = health.filter((h) => h.at >= stoppedAt + 1000 && h.at < startIssued);
  const healthBad = healthAway.filter((h) => h.status !== 503);
  report.criterion('H4 /health says 503 while the database is away', healthAway.length > 0 && healthBad.length === 0, `${healthAway.length - healthBad.length} of ${healthAway.length} polls were 503; max latency ${ms(Math.max(...healthAway.map((h) => h.latency)))}`);

  report.criterion('H4 200 again within 10 s after PostgreSQL accepts connections, without a restart', Number.isFinite(recoveredAfter) && recoveredAfter <= 10 && stack.shop.exit === null, `first 200 ${recoveredAfter.toFixed(2)} s after pg_isready; shop restarted: ${stack.shop.starts > 1 || stack.shop.exit !== null}`);
  const after = results.filter((r) => r.planned + load.t0 >= readyAt + 12000);
  const notOk = after.filter((r) => r.status !== 200);
  report.criterion('H4 stays 200 from 12 s after pg_isready', after.length > 0 && notOk.length === 0, `${after.length - notOk.length} of ${after.length}`);
  const healthAfter = health.filter((h) => h.at >= readyAt + 12000);
  report.criterion('H4 /health says 200 again', healthAfter.length > 0 && healthAfter.every((h) => h.status === 200), `${healthAfter.filter((h) => h.status === 200).length} of ${healthAfter.length}`);

  const base = mean(rss.samples.filter((s) => s.t < 8).map((s) => s.shop));
  const end = mean(rss.samples.slice(-5).map((s) => s.shop));
  const allowed = Math.max(base * 0.1, 10 * 1024);
  report.criterion('H4 RSS returns to its level', end - base <= allowed, `before ${(base / 1024).toFixed(1)} MB, peak ${(Math.max(...rss.samples.map((s) => s.shop)) / 1024).toFixed(1)} MB, after ${(end / 1024).toFixed(1)} MB, allowed rise ${(allowed / 1024).toFixed(1)} MB`);

  await stack.shop.terminate();
  await stack.fulfilment.terminate();
  return report.finish();
}

main(check);
