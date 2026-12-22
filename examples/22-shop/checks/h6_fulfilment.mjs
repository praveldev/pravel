// H6 (the other service goes away and returns) of the hardening checks: see README.md.
//
// Orders at 20 per second; SIGTERM to `fulfilment`, 15 seconds away, start it again. Passed when, while it is away,
// every order answers 503 within 3 seconds and none is written; 201 comes back without a restart of the shop; and
// the orders left at `placed` are exactly those that a line in the log of either program reports as lost.
//
// Settings: H6_AWAY (seconds away, default 15), H6_RATE (default 20).

import { ensureBuilt, createDb, freePorts, Stack, makeUsers, seedProducts, startLoad, orderBody, psql, summarise, ms, now, sleep, Report, main } from './lib.mjs';

/** Number of products in the catalogue of this check. */
const PRODUCTS = 100;
/** Seconds that the service stays away. */
const AWAY = Number(process.env.H6_AWAY ?? 15);
/** Orders per second. */
const RATE = Number(process.env.H6_RATE ?? 20);

/** Parses the JSON lines of a log; a line that is not JSON is returned as `{ raw }`. */
function parseLog(text) {
  return text
    .split('\n')
    .filter(Boolean)
    .map((line) => {
      try {
        const o = JSON.parse(line);
        return { level: o.level, ...(o.fields ?? o), raw: line };
      } catch {
        return { raw: line };
      }
    });
}

/** Runs the check and returns the exit code. */
async function check() {
  const report = new Report('H6 fulfilment goes away and returns');
  ensureBuilt();
  const [http, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h6');
  const stack = new Stack({ name: 'h6', databaseUrl, ports: [http, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h6', PRODUCTS);
  const tokens = await makeUsers(http, 4);

  const load = startLoad({
    port: http,
    rate: RATE,
    make: (i) => ({ method: 'POST', path: '/orders', headers: { authorization: `Bearer ${tokens[i % tokens.length]}` }, body: orderBody(PRODUCTS) }),
    timeout: 20000,
  });
  await sleep(6000);
  const { exit, ms: exitMs } = await stack.fulfilment.terminate(20000);
  const goneAt = now();
  report.info(`fulfilment SIGTERM: exit ${JSON.stringify(exit && { code: exit.code, signal: exit.signal })} after ${(exitMs / 1000).toFixed(2)} s`);
  await sleep(AWAY * 1000);
  const startAt = now();
  await stack.startFulfilment();
  const readyAt = now();
  report.info(`fulfilment accepts connections ${((readyAt - startAt) / 1000).toFixed(2)} s after the start`);
  await sleep(15000);
  load.stop();
  const results = await load.done;
  report.info(`generator lateness ${ms(load.lateness())}; overall ${JSON.stringify(summarise(results).byStatus)}`);
  await sleep(5000);

  const abs = (r) => r.planned + load.t0;
  // Planned after the process exited, and answered before it was started again.
  const away = results.filter((r) => abs(r) >= goneAt && abs(r) + r.latency < startAt);
  const notUnavailable = away.filter((r) => r.status !== 503);
  const slow = away.filter((r) => r.latency > 3000);
  report.criterion('H6 503 while fulfilment is away', away.length > 0 && notUnavailable.length === 0, `${away.length - notUnavailable.length} of ${away.length} were 503; others ${JSON.stringify(summarise(notUnavailable).byStatus)}`);
  report.criterion('H6 each of them within 3 s', slow.length === 0, `max ${ms(Math.max(...away.map((r) => r.latency)))}, ${slow.length} slower than 3 s`);
  report.info(`body of the 503: ${JSON.stringify([...new Set(away.map((r) => r.body))].slice(0, 1))}`);
  const around = results.filter((r) => abs(r) >= goneAt - 2000 && abs(r) < goneAt);
  report.info(`2 s before the process exited: ${JSON.stringify(summarise(around).byStatus)}`);

  const created = results.filter((r) => r.status === 201);
  const ids = new Set(created.map((r) => JSON.parse(r.body).id));
  const rows = (await psql('pravel_h6', 'SELECT id FROM orders')).split('\n').filter(Boolean).map(Number);
  report.criterion('H6 no order is written for an answer other than 201', rows.length === ids.size && rows.every((id) => ids.has(id)), `${ids.size} answers 201, ${rows.length} rows in orders`);

  const afterwards = results.filter((r) => abs(r) >= readyAt);
  const first201 = afterwards.find((r) => r.status === 201);
  const backAfter = first201 ? (abs(first201) + first201.latency - readyAt) / 1000 : Number.NaN;
  const later = results.filter((r) => abs(r) >= readyAt + 10000);
  const laterBad = later.filter((r) => r.status !== 201);
  report.criterion('H6 201 again without a restart of the shop', Number.isFinite(backAfter) && backAfter <= 10 && laterBad.length === 0 && stack.shop.starts === 1 && stack.shop.exit === null, `first 201 ${backAfter.toFixed(2)} s after fulfilment accepts connections; from 10 s on ${later.length - laterBad.length} of ${later.length} are 201`);
  const between = afterwards.filter((r) => abs(r) < readyAt + 10000 && r.status !== 201);
  report.info(`requests after the start and before 10 s that were not 201: ${JSON.stringify(summarise(between).byStatus)}`);

  // The orders left at `placed` against the lines of the logs.
  const placed = (await psql('pravel_h6', "SELECT id FROM orders WHERE status = 'placed' ORDER BY id")).split('\n').filter(Boolean).map(Number);
  const dispatched = Number(await psql('pravel_h6', "SELECT count(*) FROM orders WHERE status = 'dispatched'"));
  const lines = [...parseLog(stack.shop.log()), ...parseLog(stack.fulfilment.log())];
  const reported = new Set();
  for (const l of lines) {
    const level = String(l.level ?? '').toUpperCase();
    if ((level === 'ERROR' || level === 'WARN') && l.order_id !== undefined) reported.add(Number(l.order_id));
  }
  const unreported = placed.filter((id) => !reported.has(id));
  const notPlaced = [...reported].filter((id) => !placed.includes(id));
  report.info(`${ids.size} orders stored: ${dispatched} dispatched, ${placed.length} left at placed`);
  report.criterion('H6 every order left at placed has a line in a log', unreported.length === 0, `${placed.length - unreported.length} of ${placed.length} have a warning or error line with their id${unreported.length ? `; without: ${unreported.slice(0, 10).join(',')}` : ''}`);
  report.criterion('H6 every lost event has an order left at placed', notPlaced.length === 0, `${reported.size} orders named in warning or error lines, ${notPlaced.length} of them not at placed${notPlaced.length ? ` (${notPlaced.slice(0, 10).join(',')})` : ''}`);
  const other = lines.filter((l) => ['ERROR', 'WARN'].includes(String(l.level ?? '').toUpperCase()) && l.order_id === undefined);
  const kinds = {};
  for (const l of other) kinds[String(l.message ?? l.raw).slice(0, 110)] = (kinds[String(l.message ?? l.raw).slice(0, 110)] ?? 0) + 1;
  report.info(`warning or error lines without an order id: ${JSON.stringify(kinds)}`);
  const stuckEvents = lines.filter((l) => /event handler/.test(String(l.message ?? '')) && /failed/.test(String(l.message ?? ''))).length;
  report.info(`lines about a failed event handler: ${stuckEvents}`);

  await stack.shop.terminate();
  await stack.fulfilment.terminate();
  return report.finish();
}

main(check);
