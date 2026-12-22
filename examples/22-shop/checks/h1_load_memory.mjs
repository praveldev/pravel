// H1 (load) and H2 (memory) of the hardening checks: see README.md. They share one run of about four minutes.
//
// H1: three minutes of `GET /products?limit=20` at a fixed rate R and, beside it, `POST /orders` at 50 per second.
//     Passed when there is no 5xx and no failed connection, p99 of the last minute is at most 1.5 times that of the
//     first, every 201 has a row in `orders`, and the stock that is gone equals the sum of the quantities.
// H2: RSS of both programs every 5 seconds during the load, then for one minute without load. Passed when the mean of
//     the last 30 seconds of load is at most 10 % or 10 MB (the larger) above the mean of seconds 60 to 90.
//
// Settings: H1_RATE (requests per second of the GET stream; default a third of the measured capacity, at most 400),
// H1_SECONDS (load duration; default 180), H1_ORDER_RATE (default 50).

import fs from 'node:fs';
import path from 'node:path';
import { ensureBuilt, createDb, freePorts, Stack, makeUsers, seedProducts, probeCapacity, startLoad, orderBody, psql, summarise, ms, mean, slope, sampleRss, startDbProbe, sleep, now, Report, main, OUT } from './lib.mjs';

/** Number of products in the catalogue of this check. */
const PRODUCTS = 200;
/** Seconds of load. */
const SECONDS = Number(process.env.H1_SECONDS ?? 180);
/** Orders per second. */
const ORDER_RATE = Number(process.env.H1_ORDER_RATE ?? 50);
/** Initial stock of every product. */
const STOCK = 1_000_000_000;

/** Returns the results of one stream whose planned time lies in `[from, to)` seconds. */
const inWindow = (results, from, to) => results.filter((r) => r.planned >= from * 1000 && r.planned < to * 1000);

/** Prints a one-line text plot of the numbers, scaled between their minimum and maximum. */
function sparkline(values) {
  const bars = '▁▂▃▄▅▆▇█';
  const v = values.filter(Number.isFinite);
  const lo = Math.min(...v);
  const hi = Math.max(...v);
  return values.map((x) => (Number.isFinite(x) ? bars[hi === lo ? 0 : Math.round(((x - lo) / (hi - lo)) * (bars.length - 1))] : '?')).join('');
}

/** Runs the check and returns the exit code. */
async function check() {
  const report = new Report('H1+H2 load and memory');
  ensureBuilt();
  const [http, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h1');
  const stack = new Stack({ name: 'h1', databaseUrl, ports: [http, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h1', PRODUCTS, STOCK);
  const tokens = await makeUsers(http, 8);

  let rate = Number(process.env.H1_RATE ?? 0);
  if (!rate) {
    const probe = await probeCapacity({ port: http, path: '/products?limit=20', seconds: 10 });
    rate = Math.max(50, Math.min(400, Math.round(probe.rps / 3)));
    report.info(`closed-loop capacity of GET /products?limit=20 (16 clients, 10 s): ${probe.rps.toFixed(0)} req/s, so R = ${rate} req/s`);
  }
  report.info(`load: GET ${rate}/s + POST /orders ${ORDER_RATE}/s for ${SECONDS} s, then ${process.env.H1_IDLE ?? 60} s idle`);

  const startedAt = now();
  const probe = startDbProbe('pravel_h1');
  const rss = sampleRss(() => ({ shop: stack.shop.pid, fulfilment: stack.fulfilment.pid }), 5000);
  const orderBodies = new Map();
  const gets = startLoad({ port: http, rate, seconds: SECONDS, make: () => ({ path: '/products?limit=20' }) });
  const posts = startLoad({
    port: http,
    rate: ORDER_RATE,
    seconds: SECONDS,
    make: (i) => {
      const body = orderBody(PRODUCTS);
      orderBodies.set(i, body);
      return { method: 'POST', path: '/orders', headers: { authorization: `Bearer ${tokens[i % tokens.length]}` }, body };
    },
  });
  const [getResults, postResults] = await Promise.all([gets.done, posts.done]);
  report.info(`generator lateness (largest delay between planned and real send): GET ${ms(gets.lateness())}, POST ${ms(posts.lateness())}`);
  await sleep(Number(process.env.H1_IDLE ?? 60) * 1000);
  await rss.stop();
  await probe.stop();
  fs.writeFileSync(path.join(OUT, 'h1-probe.json'), JSON.stringify(probe.samples.map((p) => ({ ...p, at: (p.at - startedAt) / 1000 }))));

  // Where did the failures happen, and did the database path stall at the same time?
  const timeline = new Map();
  for (const r of [...getResults, ...postResults]) {
    const key = Math.floor(r.planned / 10000) * 10;
    const row = timeline.get(key) ?? {};
    const status = r.error ? `err:${r.error}` : String(r.status);
    row[status] = (row[status] ?? 0) + 1;
    timeline.set(key, row);
  }
  for (const key of [...timeline.keys()].sort((a, b) => a - b)) {
    if (Object.keys(timeline.get(key)).some((k) => k !== '200' && k !== '201')) report.info(`seconds ${key} to ${key + 10}: ${JSON.stringify(timeline.get(key))}`);
  }
  const bad = (v) => v < 0 || v >= 1000;
  const slowProbes = probe.samples.filter((p) => bad(p.inside) || bad(p.fresh) || bad(p.held));
  const worst = (key) => ms(Math.max(...probe.samples.map((p) => p[key])));
  report.info(`database probe, every second: ${probe.samples.length} samples; worst inside the container ${worst('inside')}, worst fresh login through the published port ${worst('fresh')}, worst held connection ${worst('held')}`);
  for (const p of slowProbes.slice(0, 60)) report.info(`  probe at second ${(((p.at - startedAt) / 1000) | 0)}: inside ${ms(p.inside)}, fresh ${ms(p.fresh)}, held ${ms(p.held)}; connections: ${p.activity}`);
  // H1: statuses.
  const gs = summarise(getResults);
  const ps = summarise(postResults);
  report.info(`GET  ${JSON.stringify(gs.byStatus)} p50 ${ms(gs.p50)} p99 ${ms(gs.p99)} max ${ms(gs.max)}`);
  report.info(`POST ${JSON.stringify(ps.byStatus)} p50 ${ms(ps.p50)} p99 ${ms(ps.p99)} max ${ms(ps.max)}`);
  const all = [...getResults, ...postResults];
  const fivexx = all.filter((r) => r.status >= 500).length;
  const failed = all.filter((r) => r.error).length;
  report.criterion('H1 no 5xx and no failed connection', fivexx === 0 && failed === 0, `${fivexx} responses 5xx, ${failed} failed connections of ${all.length} requests`);
  const notExpected = getResults.filter((r) => r.status !== 200).length + postResults.filter((r) => r.status !== 201).length;
  report.criterion('H1 every GET is 200 and every POST is 201', notExpected === 0, `${notExpected} other answers`);

  // H1: p99 of the last minute against the first.
  const lastFrom = SECONDS - 60;
  for (const [name, results] of [['GET', getResults], ['POST', postResults]]) {
    const first = summarise(inWindow(results, 0, 60));
    const last = summarise(inWindow(results, lastFrom, SECONDS));
    const ratio = last.p99 / first.p99;
    report.criterion(`H1 p99 last minute <= 1.5 x first minute (${name})`, ratio <= 1.5, `first ${ms(first.p99)}, last ${ms(last.p99)}, ratio ${ratio.toFixed(2)}`);
  }

  // H1: database. Every 201 has a row, and the stock gone equals the quantities.
  const created = postResults.filter((r) => r.status === 201);
  const ids = created.map((r) => JSON.parse(r.body).id);
  const rows = new Set((await psql('pravel_h1', 'SELECT id FROM orders')).split('\n').filter(Boolean).map(Number));
  const missing = ids.filter((id) => !rows.has(id));
  report.criterion('H1 every 201 has a row in orders', missing.length === 0 && rows.size === ids.length, `${ids.length} answers 201, ${rows.size} rows, ${missing.length} missing`);
  let expectedUnits = 0;
  for (const r of created) for (const item of orderBodies.get(r.i).items) expectedUnits += item.quantity;
  const gone = Number(await psql('pravel_h1', `SELECT ${STOCK}::bigint * ${PRODUCTS} - SUM(stock) FROM products`));
  const stored = Number(await psql('pravel_h1', 'SELECT COALESCE(SUM(quantity), 0) FROM order_items'));
  report.criterion('H1 stock gone equals the sum of the quantities', gone === expectedUnits && stored === expectedUnits, `stock gone ${gone}, order_items ${stored}, quantities of the 201 answers ${expectedUnits}`);
  const placed = await psql('pravel_h1', "SELECT count(*) FILTER (WHERE status = 'placed') || ' placed, ' || count(*) FILTER (WHERE status = 'dispatched') || ' dispatched' FROM orders");
  report.info(`orders after one minute of rest: ${placed}`);

  // H2: memory.
  fs.writeFileSync(path.join(OUT, 'h2-rss.json'), JSON.stringify(rss.samples));
  for (const name of ['shop', 'fulfilment']) {
    const ys = rss.samples.map((s) => s[name]);
    const at = (from, to) => mean(rss.samples.filter((s) => s.t >= from && s.t < to).map((s) => s[name]));
    const early = at(60, 90);
    const late = at(SECONDS - 30, SECONDS);
    const idle = at(SECONDS + 30, SECONDS + 60);
    const allowed = Math.max(early * 0.1, 10 * 1024);
    report.info(`${name} RSS (MB) every 5 s: ${sparkline(ys)}  start ${(ys[0] / 1024).toFixed(1)}, end of load ${(late / 1024).toFixed(1)}, idle ${(idle / 1024).toFixed(1)}`);
    report.criterion(`H2 ${name}: last 30 s of load vs seconds 60 to 90`, late - early <= allowed, `${(early / 1024).toFixed(1)} MB then ${(late / 1024).toFixed(1)} MB, rise ${((late - early) / 1024).toFixed(1)} MB, allowed ${(allowed / 1024).toFixed(1)} MB`);
    const win = rss.samples.filter((s) => s.t >= 60 && s.t <= SECONDS);
    const perMinute = slope(win.map((s) => s.t), win.map((s) => s[name])) * 60;
    report.criterion(`H2 ${name}: no steady rise from second 60 to the end of load`, perMinute * ((SECONDS - 60) / 60) <= allowed, `slope ${(perMinute / 1024).toFixed(2)} MB per minute`);
  }

  await stack.shop.terminate();
  await stack.fulfilment.terminate();
  return report.finish();
}

main(check);
