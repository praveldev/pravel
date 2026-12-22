// H3 (shutdown under load) of the hardening checks: see README.md.
//
// Five times: `POST /orders` at 50 per second, SIGTERM to the shop after 5 seconds. Passed when each time the shop exits
// with status 0 within 10 seconds, every order answered with 201 is in the database, no answer is a 5xx, the log has no
// line about a closed pool, and a client sees refused or reset connections only after the signal.
//
// Settings: H3_ROUNDS (default 5), H3_RATE (default 50).

import { ensureBuilt, createDb, freePorts, Stack, makeUsers, seedProducts, startLoad, orderBody, psql, summarise, ms, now, sleep, Report, main } from './lib.mjs';

/** Number of products in the catalogue of this check. */
const PRODUCTS = 100;
/** Number of rounds. */
const ROUNDS = Number(process.env.H3_ROUNDS ?? 5);
/** Orders per second. */
const RATE = Number(process.env.H3_RATE ?? 50);
/** Lines that mean the pool was used after it was closed (the normal line `database closed` is not one of them). */
const CLOSED_POOL = /PoolClosed|pool (?:is |was )?closed|closed pool|attempted to acquire a connection on a closed/i;

/** Runs the check and returns the exit code. */
async function check() {
  const report = new Report('H3 shutdown under load');
  ensureBuilt();
  const [http, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h3');
  const stack = new Stack({ name: 'h3', databaseUrl, ports: [http, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h3', PRODUCTS);
  const tokens = await makeUsers(http, 8);
  await stack.shop.terminate();

  for (let round = 1; round <= ROUNDS; round += 1) {
    await stack.startShop();
    const bodies = new Map();
    const load = startLoad({
      port: http,
      rate: RATE,
      make: (i) => {
        const body = orderBody(PRODUCTS);
        bodies.set(i, body);
        return { method: 'POST', path: '/orders', headers: { authorization: `Bearer ${tokens[i % tokens.length]}` }, body };
      },
      timeout: 15000,
    });
    await sleep(5000);
    const signalAt = now() - load.t0;
    const { exit, ms: exitMs } = await stack.shop.terminate(15000);
    await sleep(1500);
    load.stop();
    const results = await load.done;

    const label = `round ${round}`;
    const summary = summarise(results);
    report.info(`${label}: ${JSON.stringify(summary.byStatus)}; exit ${JSON.stringify(exit && { code: exit.code, signal: exit.signal })} after ${(exitMs / 1000).toFixed(2)} s; p99 ${ms(summary.p99)}`);
    report.criterion(`${label}: exit status 0 within 10 s`, exit !== null && exit.code === 0 && exitMs <= 10000, `status ${exit?.code ?? 'none'}, signal ${exit?.signal ?? 'none'}, ${(exitMs / 1000).toFixed(2)} s`);

    const fivexx = results.filter((r) => r.status >= 500);
    report.criterion(`${label}: no 5xx`, fivexx.length === 0, `${fivexx.length} (${[...new Set(fivexx.map((r) => `${r.status} ${r.body.slice(0, 80)}`))].join('; ')})`);
    const other = results.filter((r) => r.status && r.status !== 201 && r.status < 500);
    report.criterion(`${label}: no 4xx either`, other.length === 0, `${other.length} (${[...new Set(other.map((r) => r.status))].join(',')})`);

    const early = results.filter((r) => r.error && r.completed < signalAt);
    const late = results.filter((r) => r.error && r.completed >= signalAt);
    report.criterion(`${label}: connection errors only after the signal`, early.length === 0, `${early.length} before, ${late.length} after (${[...new Set(late.map((r) => r.error))].join(',')})`);

    const ids = results.filter((r) => r.status === 201).map((r) => JSON.parse(r.body).id);
    const rows = new Set((await psql('pravel_h3', 'SELECT id FROM orders')).split('\n').filter(Boolean).map(Number));
    const missing = ids.filter((id) => !rows.has(id));
    report.criterion(`${label}: every 201 is in the database`, missing.length === 0, `${ids.length} answers 201, ${missing.length} missing`);

    const log = stack.shop.log();
    const closed = log.split('\n').filter((l) => CLOSED_POOL.test(l));
    report.criterion(`${label}: no line about a closed pool`, closed.length === 0, closed.length ? closed.slice(0, 2).join(' | ') : '0 lines');
    const timeouts = log.split('\n').filter((l) => /ERROR|WARN/.test(l)).length;
    report.info(`${label}: ${timeouts} warning or error lines in the shop log; ${rows.size} orders in total so far`);
  }

  const left = await psql('pravel_h3', "SELECT count(*) FROM orders WHERE status = 'placed'");
  report.info(`orders left at placed after ${ROUNDS} rounds (a shutdown can leave some, so this is not a failure): ${left}`);
  await stack.fulfilment.terminate();
  return report.finish();
}

main(check);
