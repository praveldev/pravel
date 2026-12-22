// H5 (slow clients) of the hardening checks: see README.md.
//
// 500 connections at a time, one kind after the other, while `GET /health` is asked once per second:
//   (a) half a request head: closed after the header timeout of A2 (H5_HEADER_TIMEOUT seconds, default 60);
//   (b) the head of a `POST /orders` with a valid token, then one byte of body per second: 408 after 10 seconds;
//   (c) a pipelined run of requests for a large page, and nothing is ever read: no limit exists, so this measures the
//       memory of the stuck connections and does not judge;
//   (d) half a TCP frame on the port of the events: closed after 30 seconds;
//   then SIGTERM while 500 half heads are open: the shop must end within its shutdown timeout (10 seconds).
// `/health` must stay under 100 ms during all of it, except (c): there the clients ask for 150,000 pages at once, and
// `/health` waits with them for one of the ten database connections of the shop. It must still answer 200.
//
// Settings: H5_N (connections per kind, default 500), H5_HEADER_TIMEOUT (default 60), H5_PHASES (default a,b,c,d,s).

import http from 'node:http';
import net from 'node:net';
import { ensureBuilt, createDb, freePorts, Stack, makeUsers, seedProducts, psql, request, rssKb, percentile, ms, now, sleep, Report, main } from './lib.mjs';

/** Connections per kind. */
const N = Number(process.env.H5_N ?? 500);
/** Phases to run, from `H5_PHASES` (default all): a, b, c, d and s for the SIGTERM test. */
const phases = new Set((process.env.H5_PHASES ?? 'a,b,c,d,s').split(','));
/** Seconds that the header timeout is expected to be. */
const HEADER_TIMEOUT = Number(process.env.H5_HEADER_TIMEOUT ?? 60);

/** Opens `count` TCP connections in small batches. Each record has `socket`, `t0`, `closedAt`, `bytes` and `first`. */
async function openMany(port, count, onConnect) {
  const conns = [];
  for (let i = 0; i < count; i += 1) {
    const conn = { socket: net.connect(port, '127.0.0.1'), t0: now(), closedAt: null, bytes: 0, first: '', connected: false };
    conn.socket.on('connect', () => {
      conn.connected = true;
      conn.t0 = now();
      onConnect(conn);
    });
    conn.socket.on('data', (d) => {
      conn.bytes += d.length;
      conn.firstAt ??= now();
      if (conn.first.length < 200) conn.first += d.toString('latin1').slice(0, 200);
    });
    conn.socket.on('error', (e) => {
      conn.error = e.code;
    });
    conn.socket.on('close', () => {
      conn.closedAt ??= now();
    });
    conns.push(conn);
    if (i % 50 === 49) await sleep(20);
  }
  const ok = await (async () => {
    const end = now() + 10000;
    while (now() < end && conns.some((c) => !c.connected && c.closedAt === null)) await sleep(50);
    return conns.filter((c) => c.connected).length;
  })();
  return { conns, connected: ok };
}

/** Closes every connection of a list. */
function destroyAll(conns) {
  for (const c of conns) c.socket.destroy();
}

/** Runs the check and returns the exit code. */
async function check() {
  const report = new Report('H5 slow clients');
  ensureBuilt();
  const [httpPort, tcp, ful] = await freePorts(3);
  const databaseUrl = await createDb('pravel_h5');
  const stack = new Stack({ name: 'h5', databaseUrl, ports: [httpPort, tcp, ful] });
  await stack.start();
  await seedProducts('pravel_h5', 100);
  const [token] = await makeUsers(httpPort, 1);

  // `/health` once per second, each time on a new connection, tagged with the phase that is running.
  let phase = 'start';
  const health = [];
  let healthOn = true;
  const healthLoop = (async () => {
    while (healthOn) {
      const r = await request({ port: httpPort, path: '/health', timeout: 5000, agent: new http.Agent({ keepAlive: false }) });
      health.push({ phase, status: r.status, error: r.error, latency: r.ms });
      await sleep(Math.max(0, 1000 - r.ms));
    }
  })();
  const shopRss = () => rssKb(stack.shop.pid);
  const baseline = await shopRss();
  report.info(`shop RSS at rest: ${(baseline / 1024).toFixed(1)} MB`);

  // (a) half a request head.
  phase = 'a';
  if (phases.has('a')) {
    const rss0 = await shopRss();
    const { conns, connected } = await openMany(httpPort, N, (c) => c.socket.write('GET /health HTTP/1.1\r\nHost: shop\r\nX-Slow: '));
    const deadline = now() + (HEADER_TIMEOUT + 10) * 1000;
    while (now() < deadline && conns.some((c) => c.closedAt === null)) await sleep(250);
    const closed = conns.filter((c) => c.closedAt !== null);
    const times = closed.map((c) => (c.closedAt - c.t0) / 1000);
    const rssHeld = await shopRss();
    report.info(`(a) ${connected} connected, ${closed.length} closed by the server; closing times ${times.length ? `${Math.min(...times).toFixed(1)} to ${Math.max(...times).toFixed(1)} s` : 'none'}; shop RSS ${(rss0 / 1024).toFixed(1)} MB before, ${(rssHeld / 1024).toFixed(1)} MB at the end of the wait`);
    const inWindow = times.filter((t) => t >= HEADER_TIMEOUT - 2 && t <= HEADER_TIMEOUT + 5).length;
    report.criterion(`H5a every half head is closed after the header timeout (${HEADER_TIMEOUT} s)`, connected === N && inWindow === N, `${inWindow} of ${connected} closed between ${HEADER_TIMEOUT - 2} and ${HEADER_TIMEOUT + 5} s; ${conns.length - closed.length} still open after ${HEADER_TIMEOUT + 10} s${closed.length ? `; reply seen: ${JSON.stringify(closed[0].first.split('\r\n')[0])}` : ''}`);
    destroyAll(conns);
    await sleep(1000);
  }

  // (b) the head of a valid POST, then one byte of body per second.
  phase = 'b';
  if (phases.has('b')) {
    const head = `POST /orders HTTP/1.1\r\nHost: shop\r\nauthorization: Bearer ${token}\r\ncontent-type: application/json\r\ncontent-length: 400\r\n\r\n`;
    const { conns, connected } = await openMany(httpPort, N, (c) => {
      c.socket.write(`${head}{`);
      c.timer = setInterval(() => {
        if (!c.socket.destroyed) c.socket.write(' ');
      }, 1000);
    });
    const deadline = now() + 25000;
    while (now() < deadline && conns.some((c) => !c.first.includes('\r\n'))) await sleep(250);
    for (const c of conns) clearInterval(c.timer);
    const answered = conns.filter((c) => c.first.includes('\r\n'));
    const statuses = {};
    for (const c of answered) {
      const status = c.first.split(' ')[1];
      statuses[status] = (statuses[status] ?? 0) + 1;
    }
    const answerTimes = answered.map((c) => (c.firstAt - c.t0) / 1000);
    const closeTimes = conns.filter((c) => c.closedAt !== null).map((c) => (c.closedAt - c.t0) / 1000);
    report.info(`(b) ${connected} connected, answers ${JSON.stringify(statuses)}; connections closed at ${closeTimes.length ? `${Math.min(...closeTimes).toFixed(1)} to ${Math.max(...closeTimes).toFixed(1)} s` : 'never'}`);
    const first = conns.map((c) => c.first).find(Boolean);
    if (first) report.info(`(b) first reply: ${JSON.stringify(first.slice(0, 160))}`);
    const at408 = conns.filter((c) => c.first.startsWith('HTTP/1.1 408') && c.firstAt - c.t0 >= 9000 && c.firstAt - c.t0 <= 14000).length;
    const all408 = conns.filter((c) => c.first.startsWith('HTTP/1.1 408')).length;
    report.criterion('H5b 408 after 10 s for every slow body', connected === N && at408 === N, `${all408} of ${connected} answered 408 (${at408} of them between 9 and 14 s after the head; answer times ${answerTimes.length ? `${Math.min(...answerTimes).toFixed(1)} to ${Math.max(...answerTimes).toFixed(1)} s` : 'none'}); answers ${JSON.stringify(statuses)}`);
    const stored = await psql('pravel_h5', 'SELECT count(*) FROM orders');
    report.criterion('H5b no order was stored', stored === '0', `${stored} rows in orders`);
    destroyAll(conns);
    await sleep(1000);
  }

  // (c) reads nothing from a large answer: measure memory, do not judge.
  phase = 'c';
  if (phases.has('c')) {
    const rss0 = await shopRss();
    const request1 = 'GET /products?limit=100 HTTP/1.1\r\nHost: shop\r\n\r\n';
    const burst = request1.repeat(300);
    const { conns, connected } = await openMany(httpPort, N, (c) => {
      c.socket.pause();
      c.socket.write(burst);
    });
    await sleep(15000);
    const rssHeld = await shopRss();
    await sleep(15000);
    const rssLater = await shopRss();
    const stillOpen = conns.filter((c) => c.closedAt === null).length;
    report.info(`(c) ${connected} connections stuck on a large answer (300 pipelined requests for a page of 100 products, nothing read); ${stillOpen} still open after 30 s`);
    report.info(`(c) shop RSS: ${(rss0 / 1024).toFixed(1)} MB before, ${(rssHeld / 1024).toFixed(1)} MB after 15 s, ${(rssLater / 1024).toFixed(1)} MB after 30 s; per stuck connection ${((rssLater - rss0) / connected).toFixed(1)} KB`);
    report.info('(c) not judged: hyper has no write timeout (finding in section 3 of the specification). A reverse proxy is the usual answer.');
    destroyAll(conns);
    await sleep(3000);
    const rssAfter = await shopRss();
    report.info(`(c) shop RSS 3 s after the clients closed: ${(rssAfter / 1024).toFixed(1)} MB`);
  }

  // (d) half a TCP frame on the port of the events.
  phase = 'd';
  if (phases.has('d')) {
    const { conns, connected } = await openMany(tcp, N, (c) => c.socket.write('120#{"pattern":"order_plac'));
    const deadline = now() + 40000;
    while (now() < deadline && conns.some((c) => c.closedAt === null)) await sleep(250);
    const closed = conns.filter((c) => c.closedAt !== null);
    const times = closed.map((c) => (c.closedAt - c.t0) / 1000);
    report.info(`(d) ${connected} connected, ${closed.length} closed by the server; closing times ${times.length ? `${Math.min(...times).toFixed(1)} to ${Math.max(...times).toFixed(1)} s` : 'none'}`);
    const inWindow = times.filter((t) => t >= 28 && t <= 35).length;
    report.criterion('H5d every half frame is closed after 30 s', connected === N && inWindow === N, `${inWindow} of ${connected} closed between 28 and 35 s; ${conns.length - closed.length} still open after 40 s`);
    destroyAll(conns);
    await sleep(1000);
  }

  // /health during everything.
  phase = 'sigterm';
  healthOn = false;
  await healthLoop;
  const byPhase = {};
  for (const h of health) (byPhase[h.phase] ??= []).push(h);
  for (const [name, list] of Object.entries(byPhase)) {
    const lat = list.map((h) => h.latency);
    report.info(`/health in phase ${name}: ${list.length} polls, p50 ${ms(percentile(lat, 50))}, max ${ms(Math.max(...lat))}, statuses ${JSON.stringify([...new Set(list.map((h) => h.status ?? h.error))])}`);
  }
  const judged = health.filter((h) => h.phase !== 'c');
  const worst = Math.max(...judged.map((h) => h.latency));
  const bad = health.filter((h) => h.status !== 200);
  report.criterion('H5 /health answers 200 throughout, and under 100 ms outside (c)', worst < 100 && bad.length === 0, `${health.length} polls, max ${ms(worst)}, p99 ${ms(percentile(judged.map((h) => h.latency), 99))}, ${bad.length} not 200`);

  // SIGTERM while 500 half heads are open.
  if (phases.has('s')) {
    const { conns, connected } = await openMany(httpPort, N, (c) => c.socket.write('GET /health HTTP/1.1\r\nHost: shop\r\nX-Slow: '));
    await sleep(500);
    const { exit, ms: exitMs } = await stack.shop.terminate(30000);
    report.info(`SIGTERM with ${connected} half heads open: exit ${JSON.stringify(exit && { code: exit.code, signal: exit.signal })} after ${(exitMs / 1000).toFixed(2)} s`);
    report.criterion('H5 SIGTERM during (a) ends within the shutdown timeout (10 s)', exit !== null && exitMs <= 11000, `${(exitMs / 1000).toFixed(2)} s, status ${exit?.code ?? 'none'}`);
    destroyAll(conns);
  }
  await stack.fulfilment.terminate();
  return report.finish();
}

main(check);
