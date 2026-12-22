// Shared helpers of the hardening checks H1 to H6 (see README.md).
//
// Node 22, no packages. Every check is a script of its own that imports this file, starts the programs it needs on
// free ports, writes the logs of both programs to an output directory, prints figures, ends with PASS or FAIL, and
// removes every process and database it made, also when it fails or is interrupted.

import { execFile, execFileSync, spawn } from 'node:child_process';
import { createHash, createHmac, pbkdf2Sync, randomBytes } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/** Directory of the checks. */
export const HERE = path.dirname(fileURLToPath(import.meta.url));
/** The `examples` workspace. */
export const ROOT = path.resolve(HERE, '..', '..');
/** Cargo target directory that holds the release builds. */
export const TARGET = process.env.CARGO_TARGET_DIR ?? path.join(ROOT, 'target');
/** Name of the throw-away PostgreSQL container. */
export const PG_CONTAINER = process.env.PG_CONTAINER ?? 'pravel-shop-db';
/** Address of the PostgreSQL container, with the test user of the application. */
export const PG_BASE = process.env.PG_BASE ?? 'postgres://postgres:shop@127.0.0.1:55432';
/** Directory for logs and result files of one run. */
export const OUT = process.env.CHECKS_OUT ?? fs.mkdtempSync(path.join(os.tmpdir(), 'pravel-checks-'));
fs.mkdirSync(OUT, { recursive: true });

/** Cleanup actions, run in reverse order when the script ends for any reason. */
const cleanups = [];
/** Whether the cleanup already ran. */
let cleaned = false;

/** Registers a synchronous action that runs when the script ends, also after a failure or a signal. */
export function onCleanup(fn) {
  cleanups.push(fn);
}

/** Runs all registered cleanup actions once, newest first, and ignores their errors. */
export function runCleanups() {
  if (cleaned) return;
  cleaned = true;
  for (const fn of cleanups.reverse()) {
    try {
      fn();
    } catch {
      // A failing cleanup must not stop the others.
    }
  }
}

process.on('exit', runCleanups);
for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
  process.on(sig, () => {
    console.error(`received ${sig}, cleaning up`);
    runCleanups();
    process.exit(130);
  });
}

/** Waits for the given number of milliseconds. */
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Returns the current time in milliseconds with sub-millisecond precision, from a monotonic clock. */
export const now = () => performance.now();

/** Reserves `count` free TCP ports on 127.0.0.1 and returns them. */
export async function freePorts(count) {
  const servers = [];
  const ports = [];
  for (let i = 0; i < count; i += 1) {
    const server = net.createServer();
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    ports.push(server.address().port);
    servers.push(server);
  }
  await Promise.all(servers.map((s) => new Promise((resolve) => s.close(resolve))));
  return ports;
}

/** Runs a command and returns its standard output. Rejects with the standard error when the command fails. */
export function run(cmd, args, options = {}) {
  return new Promise((resolve, reject) => {
    execFile(cmd, args, { maxBuffer: 64 * 1024 * 1024, ...options }, (error, stdout, stderr) => {
      if (error) reject(new Error(`${cmd} ${args.join(' ')} failed: ${stderr || error.message}`));
      else resolve(stdout);
    });
  });
}

/** Builds the release binaries of the shop and the fulfilment service. Does nothing when they are up to date. */
export function ensureBuilt() {
  execFileSync('cargo', ['build', '--release', '-p', 'shop', '--bins'], {
    cwd: ROOT,
    stdio: 'inherit',
    env: { ...process.env, CARGO_TARGET_DIR: TARGET },
  });
}

/** Runs one SQL statement in the given database inside the container and returns its output as text. */
export function psql(db, sql) {
  return run('docker', ['exec', '-i', PG_CONTAINER, 'psql', '-U', 'postgres', '-d', db, '-v', 'ON_ERROR_STOP=1', '-At', '-c', sql]).then((s) => s.trim());
}

/** Creates a database of this check and drops it again when the script ends. */
export async function createDb(name) {
  await psql('postgres', `DROP DATABASE IF EXISTS ${name} WITH (FORCE)`);
  await psql('postgres', `CREATE DATABASE ${name}`);
  onCleanup(() => {
    try {
      execFileSync('docker', ['exec', PG_CONTAINER, 'psql', '-U', 'postgres', '-d', 'postgres', '-c', `DROP DATABASE IF EXISTS ${name} WITH (FORCE)`], { stdio: 'ignore', timeout: 15000 });
    } catch {
      // The database may be unreachable at the end of H4; it is throw-away anyway.
    }
  });
  return `${PG_BASE}/${name}`;
}

/** Polls until `fn` returns a truthy value or the time is up. Returns that value, or `null` after the time. */
export async function waitFor(fn, timeoutMs, stepMs = 100) {
  const end = now() + timeoutMs;
  while (now() < end) {
    const value = await fn().catch(() => null);
    if (value) return value;
    await sleep(stepMs);
  }
  return null;
}

/** Returns true when something accepts TCP connections on the port. */
export function portOpen(port) {
  return new Promise((resolve) => {
    const socket = net.connect(port, '127.0.0.1');
    socket.once('connect', () => {
      socket.destroy();
      resolve(true);
    });
    socket.once('error', () => resolve(false));
  });
}

/** One program under test: starts a release binary, keeps its log in a file, and can be signalled. */
export class Program {
  /** Creates the description of a program; `name` names the log file, `env` is added to the environment. */
  constructor(name, binary, env) {
    this.name = name;
    this.binary = binary;
    this.env = env;
    this.child = null;
    this.exit = null;
    this.exitPromise = null;
    this.logPath = null;
    this.starts = 0;
  }

  /** Starts the process with a raised limit of open files. The log goes to a file, so a full pipe cannot stall it. */
  start() {
    this.starts += 1;
    this.logPath = path.join(OUT, `${this.name}-${this.starts}.log`);
    const fd = fs.openSync(this.logPath, 'w');
    this.exit = null;
    this.child = spawn('/bin/sh', ['-c', 'ulimit -n 20000 2>/dev/null; exec "$0"', this.binary], {
      env: { ...process.env, ...this.env },
      stdio: ['ignore', fd, fd],
    });
    fs.closeSync(fd);
    this.startedAt = now();
    this.exitPromise = new Promise((resolve) => {
      this.child.once('exit', (code, signal) => {
        this.exit = { code, signal, at: now() };
        resolve(this.exit);
      });
    });
    onCleanup(() => this.kill());
    return this;
  }

  /** Returns the process id, or `null` when the program is not running. */
  get pid() {
    return this.child && this.exit === null ? this.child.pid : null;
  }

  /** Sends a signal to the process. */
  signal(sig) {
    if (this.pid) this.child.kill(sig);
  }

  /** Kills the process at once, without waiting. */
  kill() {
    if (this.pid) this.child.kill('SIGKILL');
  }

  /** Sends SIGTERM and waits for the exit. Returns the exit record and how long it took in milliseconds. */
  async terminate(limitMs = 20000) {
    const at = now();
    this.signal('SIGTERM');
    const exit = await Promise.race([this.exitPromise, sleep(limitMs).then(() => null)]);
    if (exit === null) this.kill();
    return { exit, ms: (exit ? exit.at : now()) - at };
  }

  /** Returns the whole log as text. */
  log() {
    return this.logPath ? fs.readFileSync(this.logPath, 'utf8') : '';
  }
}

/** The shop and the fulfilment service of one check, on free ports, with a database of their own. */
export class Stack {
  /** Reserves the ports, and creates the programs; nothing runs until `start`. */
  constructor({ name, databaseUrl, ports }) {
    const [http_, tcp, fulfilment] = ports;
    this.http = http_;
    this.tcp = tcp;
    this.fulfilmentPort = fulfilment;
    this.secret = randomBytes(32).toString('hex');
    this.databaseUrl = databaseUrl;
    const env = {
      DATABASE_URL: databaseUrl,
      JWT_SECRET: this.secret,
      SHOP_HTTP_ADDRESS: `127.0.0.1:${http_}`,
      SHOP_TCP_ADDRESS: `127.0.0.1:${tcp}`,
      FULFILMENT_TCP_ADDRESS: `127.0.0.1:${fulfilment}`,
      RUST_LOG: process.env.RUST_LOG ?? 'info',
    };
    this.shop = new Program(`${name}-shop`, path.join(TARGET, 'release', 'shop'), env);
    this.fulfilment = new Program(`${name}-fulfilment`, path.join(TARGET, 'release', 'fulfilment'), env);
  }

  /** Starts the fulfilment service and waits until it accepts connections. Throws after 20 seconds. */
  async startFulfilment() {
    this.fulfilment.start();
    const up = await waitFor(() => portOpen(this.fulfilmentPort), 20000);
    if (!up) throw new Error(`fulfilment did not start:\n${this.fulfilment.log()}`);
  }

  /** Starts the shop and waits until `/health` answers 200. Throws after 30 seconds. */
  async startShop() {
    this.shop.start();
    const up = await waitFor(async () => (this.shop.exit === null ? (await request({ port: this.http, path: '/health', timeout: 2000 })).status === 200 : true), 30000);
    if (!up || this.shop.exit !== null) throw new Error(`shop did not start:\n${this.shop.log()}`);
  }

  /** Starts both programs, fulfilment first. */
  async start() {
    await this.startFulfilment();
    await this.startShop();
  }
}

/** Creates the agent that keeps connections alive, with room for a very large number of sockets. */
export function makeAgent() {
  return new http.Agent({ keepAlive: true, maxSockets: 4096, maxFreeSockets: 256 });
}

/** Sends one HTTP request and resolves with `{ status, body, ms }`, or `{ error, ms }`. Never rejects. */
export function request({ port, method = 'GET', path: p = '/', headers = {}, body, agent, timeout = 30000 }) {
  return new Promise((resolve) => {
    const t0 = now();
    const payload = body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body);
    const h = { ...headers };
    if (payload !== undefined) {
      h['content-type'] ??= 'application/json';
      h['content-length'] = Buffer.byteLength(payload);
    }
    const req = http.request({ host: '127.0.0.1', port, method, path: p, headers: h, agent, timeout }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, body: Buffer.concat(chunks).toString('utf8'), ms: now() - t0 }));
      res.on('error', (error) => resolve({ error: error.code ?? error.message, ms: now() - t0 }));
    });
    req.on('timeout', () => req.destroy(Object.assign(new Error('timeout'), { code: 'ETIMEDOUT_CLIENT' })));
    req.on('error', (error) => resolve({ error: error.code ?? error.message, ms: now() - t0 }));
    if (payload !== undefined) req.write(payload);
    req.end();
  });
}

/** Registers `count` accounts through the API and logs them in. Returns their tokens (valid for 15 minutes). */
export async function makeUsers(port, count, prefix = 'user') {
  const tokens = [];
  for (let i = 0; i < count; i += 1) {
    const email = `${prefix}${i}-${randomBytes(3).toString('hex')}@example.com`;
    const credentials = { email, password: 'test-password-1234' };
    const registered = await request({ port, method: 'POST', path: '/auth/register', body: credentials });
    if (registered.status !== 201) throw new Error(`register failed: ${registered.status} ${registered.body} ${registered.error ?? ''}`);
    const login = await request({ port, method: 'POST', path: '/auth/login', body: credentials });
    if (login.status !== 200 && login.status !== 201) throw new Error(`login failed: ${login.status} ${login.body}`);
    tokens.push(JSON.parse(login.body).access_token);
  }
  return tokens;
}

/** Inserts `count` products with long names (so that a page is large) and a huge stock, straight into the database. */
export async function seedProducts(db, count, stock = 1_000_000_000) {
  await psql(db, `INSERT INTO products (name, price_cents, stock) SELECT 'Product ' || g || ' ' || repeat('x', 120), 100 + g, ${stock} FROM generate_series(1, ${count}) g`);
}

/** Returns the body of a plausible order: one to three distinct products, quantity one to three each. */
export function orderBody(productCount, random = Math.random) {
  const items = [];
  const taken = new Set();
  const n = 1 + Math.floor(random() * 3);
  while (items.length < n) {
    const id = 1 + Math.floor(random() * productCount);
    if (taken.has(id)) continue;
    taken.add(id);
    items.push({ product_id: id, quantity: 1 + Math.floor(random() * 3) });
  }
  return { country: 'VN', items };
}

/** Returns the value at percentile `p` (0 to 100) of the numbers, or `NaN` when there are none. */
export function percentile(values, p) {
  if (values.length === 0) return NaN;
  const sorted = [...values].sort((a, b) => a - b);
  const index = Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1);
  return sorted[Math.max(0, index)];
}

/** Summarises results of the load generator: counts by status and error, and latency percentiles in milliseconds. */
export function summarise(results) {
  const byStatus = {};
  const lat = [];
  for (const r of results) {
    const key = r.error ? `err:${r.error}` : String(r.status);
    byStatus[key] = (byStatus[key] ?? 0) + 1;
    lat.push(r.latency);
  }
  return { n: results.length, byStatus, p50: percentile(lat, 50), p99: percentile(lat, 99), max: lat.length ? Math.max(...lat) : NaN };
}

/** Formats a number of milliseconds with one decimal. */
export const ms = (v) => (Number.isFinite(v) ? `${v.toFixed(1)} ms` : 'n/a');

/**
 * Sends requests at a fixed rate. Request `i` is planned at `start + i * 1000 / rate`; its latency is measured from
 * that planned time, not from the moment it was sent, so a server (or a generator) that stalls shows in the figures.
 *
 * `make(i)` returns `{ method, path, headers, body }`. `onResult(result)` is called for each finished request.
 * Returns a handle: `stop()` ends the planning, `done` resolves with all results once every request has finished,
 * `lateness()` returns the largest delay between planned and real sending (the health of the generator itself).
 */
export function startLoad({ port, rate, seconds = Infinity, make, onResult, timeout = 30000, agent = makeAgent() }) {
  const results = [];
  const t0 = now();
  let issued = 0;
  let finished = 0;
  let stopped = false;
  let maxLate = 0;
  let timer;
  let resolveDone;
  const done = new Promise((resolve) => {
    resolveDone = resolve;
  });
  /** Completes the run when planning has ended and every request has finished. */
  const maybeDone = () => {
    if (stopped && finished === issued) {
      agent.destroy();
      resolveDone(results);
    }
  };
  /** Sends every request whose planned time has come. */
  const tick = () => {
    const elapsed = now() - t0;
    if (elapsed >= seconds * 1000) {
      handle.stop();
      return;
    }
    while (issued < (elapsed * rate) / 1000) {
      const i = issued;
      issued += 1;
      const planned = (i * 1000) / rate;
      maxLate = Math.max(maxLate, now() - t0 - planned);
      const spec = make(i);
      request({ port, agent, timeout, ...spec }).then((res) => {
        const result = { i, planned, completed: now() - t0, latency: now() - t0 - planned, status: res.status, error: res.error, body: res.body };
        results.push(result);
        finished += 1;
        if (onResult) onResult(result);
        maybeDone();
      });
    }
  };
  timer = setInterval(tick, 2);
  const handle = {
    t0,
    done,
    results,
    /** Stops planning new requests. */
    stop() {
      if (stopped) return;
      stopped = true;
      clearInterval(timer);
      maybeDone();
    },
    /** Returns the largest delay of the generator itself in milliseconds. */
    lateness: () => maxLate,
    /** Returns the number of requests sent so far. */
    issued: () => issued,
  };
  return handle;
}

/** Measures a closed-loop request rate with `concurrency` clients for `seconds`, to choose a safe open-loop rate. */
export async function probeCapacity({ port, path: p, concurrency = 16, seconds = 10 }) {
  const agent = makeAgent();
  const end = now() + seconds * 1000;
  let count = 0;
  let failed = 0;
  /** One client: sends the next request as soon as the last one is answered. */
  const worker = async () => {
    while (now() < end) {
      const r = await request({ port, path: p, agent });
      if (r.status === 200) count += 1;
      else failed += 1;
    }
  };
  await Promise.all(Array.from({ length: concurrency }, worker));
  agent.destroy();
  return { rps: count / seconds, failed };
}

/** Reads the resident set size of a process in kilobytes through `ps`. Returns `NaN` when the process is gone. */
export async function rssKb(pid) {
  try {
    return Number.parseInt((await run('ps', ['-o', 'rss=', '-p', String(pid)])).trim(), 10);
  } catch {
    return Number.NaN;
  }
}

/** Samples the RSS of named processes every `intervalMs`. `pids` is a function that returns `{ name: pid }`. */
export function sampleRss(pids, intervalMs = 5000) {
  const samples = [];
  const t0 = now();
  let stopped = false;
  const loop = (async () => {
    while (!stopped) {
      const row = { t: (now() - t0) / 1000 };
      for (const [name, pid] of Object.entries(pids())) row[name] = pid ? await rssKb(pid) : Number.NaN;
      samples.push(row);
      await sleep(intervalMs);
    }
  })();
  return {
    samples,
    /** Ends the sampling. */
    async stop() {
      stopped = true;
      await loop;
    },
  };
}

/** Builds one PostgreSQL protocol message: an optional type byte, a length, and the payload. */
function pgMessage(type, payload) {
  const head = Buffer.alloc(type ? 5 : 4);
  if (type) head.write(type, 0, 'latin1');
  head.writeInt32BE(payload.length + 4, type ? 1 : 0);
  return Buffer.concat([head, payload]);
}

/** Returns the bytes of `a` xor `b` (same length). */
const xor = (a, b) => Buffer.from(a.map((byte, i) => byte ^ b[i]));

/**
 * A minimal PostgreSQL client (protocol 3, SCRAM-SHA-256, simple queries) used only to probe the database through the
 * published port. `open()` connects and logs in; `query(sql)` resolves when the server is ready again. Both reject
 * after `timeoutMs`. It keeps no result rows.
 */
export class PgProbe {
  /** Describes a connection to the database of `PG_BASE` named `database`. */
  constructor(database = 'postgres', timeoutMs = 10000) {
    const url = new URL(PG_BASE);
    this.host = url.hostname;
    this.port = Number(url.port);
    this.user = decodeURIComponent(url.username);
    this.password = decodeURIComponent(url.password);
    this.database = database;
    this.timeoutMs = timeoutMs;
    this.socket = null;
    this.buffer = Buffer.alloc(0);
    this.waiter = null;
  }

  /** Waits for the next complete message and returns `{ type, body }`; rejects after the timeout. */
  next() {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.waiter = null;
        reject(new Error('timeout'));
      }, this.timeoutMs);
      this.waiter = () => {
        if (this.buffer.length < 5) return false;
        const length = this.buffer.readInt32BE(1);
        if (this.buffer.length < 1 + length) return false;
        const message = { type: String.fromCharCode(this.buffer[0]), body: this.buffer.subarray(5, 1 + length) };
        this.buffer = this.buffer.subarray(1 + length);
        clearTimeout(timer);
        this.waiter = null;
        resolve(message);
        return true;
      };
      this.waiter();
    });
  }

  /** Connects, authenticates with SCRAM-SHA-256 and waits for ReadyForQuery. */
  async open() {
    this.close();
    this.buffer = Buffer.alloc(0);
    const socket = net.connect(this.port, this.host);
    this.socket = socket;
    const failed = new Promise((_, reject) => {
      socket.once('error', reject);
      socket.once('close', () => reject(new Error('closed')));
    });
    failed.catch(() => {});
    socket.on('data', (data) => {
      this.buffer = Buffer.concat([this.buffer, data]);
      if (this.waiter) this.waiter();
    });
    const step = (p) => Promise.race([p, failed]);
    await step(new Promise((resolve) => socket.once('connect', resolve)));
    const params = Buffer.from(`user\0${this.user}\0database\0${this.database}\0\0`);
    socket.write(pgMessage(null, Buffer.concat([Buffer.from([0, 3, 0, 0]), params])));
    let message = await step(this.next());
    if (message.type !== 'R' || message.body.readInt32BE(0) !== 10) throw new Error(`unexpected start of login: ${message.type}`);
    const nonce = randomBytes(18).toString('base64');
    const firstBare = `n=,r=${nonce}`;
    const mech = Buffer.from('SCRAM-SHA-256\0');
    const first = Buffer.from(`n,,${firstBare}`);
    const lenBuf = Buffer.alloc(4);
    lenBuf.writeInt32BE(first.length);
    socket.write(pgMessage('p', Buffer.concat([mech, lenBuf, first])));
    message = await step(this.next());
    const serverFirst = message.body.subarray(4).toString();
    const fields = Object.fromEntries(serverFirst.split(',').map((kv) => [kv[0], kv.slice(2)]));
    const salted = pbkdf2Sync(this.password, Buffer.from(fields.s, 'base64'), Number(fields.i), 32, 'sha256');
    const clientKey = createHmac('sha256', salted).update('Client Key').digest();
    const storedKey = createHash('sha256').update(clientKey).digest();
    const withoutProof = `c=biws,r=${fields.r}`;
    const authMessage = `${firstBare},${serverFirst},${withoutProof}`;
    const proof = xor(clientKey, createHmac('sha256', storedKey).update(authMessage).digest()).toString('base64');
    socket.write(pgMessage('p', Buffer.from(`${withoutProof},p=${proof}`)));
    for (;;) {
      message = await step(this.next());
      if (message.type === 'E') throw new Error('login refused');
      if (message.type === 'Z') return;
    }
  }

  /** Runs a simple query and waits until the server is ready again. */
  async query(sql) {
    this.socket.write(pgMessage('Q', Buffer.from(`${sql}\0`)));
    for (;;) {
      const message = await this.next();
      if (message.type === 'E') throw new Error('query failed');
      if (message.type === 'Z') return;
    }
  }

  /** Closes the connection. */
  close() {
    if (this.socket) this.socket.destroy();
    this.socket = null;
  }
}

/**
 * Probes the database path every second from three sides, to tell a stalled database from a stalled application:
 * `inside` runs `SELECT 1` through `docker exec` (inside the container, no port forwarding), `fresh` logs in through the
 * published port and runs `SELECT 1`, `held` runs `SELECT 1` on one connection that stays open (like a pooled one).
 * Returns `{ samples, stop() }`; each sample has `at` and the three times in ms (-1 for a failure, 10000 for a timeout).
 */
export function startDbProbe(database = 'postgres') {
  const samples = [];
  let stopped = false;
  const held = new PgProbe(database);
  let heldOpen = false;
  /** Times a call; returns the milliseconds, or -1 when it throws, or the timeout when it timed out. */
  const timed = async (fn) => {
    const t = now();
    try {
      await fn();
      return now() - t;
    } catch (error) {
      return error.message === 'timeout' ? 10000 : -1;
    }
  };
  let activity = '';
  const loop = (async () => {
    while (!stopped) {
      const at = now();
      const [fresh, inside, heldMs] = await Promise.all([
        timed(async () => {
          const p = new PgProbe(database);
          try {
            await p.open();
            await p.query('SELECT 1');
          } finally {
            p.close();
          }
        }),
        timed(async () => {
          activity = await psql('postgres', `SELECT count(*) || ' total, ' || count(*) FILTER (WHERE datname = '${database}') || ' in ${database}, ' || count(*) FILTER (WHERE datname LIKE '%sqlx_test%') || ' in sqlx tests of someone else, ' || count(*) FILTER (WHERE state = 'active') || ' active' FROM pg_stat_activity WHERE backend_type = 'client backend'`);
        }),
        timed(async () => {
          if (!heldOpen) {
            await held.open();
            heldOpen = true;
          }
          try {
            await held.query('SELECT 1');
          } catch (error) {
            heldOpen = false;
            held.close();
            throw error;
          }
        }),
      ]);
      samples.push({ at, inside, fresh, held: heldMs, activity });
      await sleep(Math.max(0, 1000 - (now() - at)));
    }
  })();
  return {
    samples,
    /** Ends the probe. */
    async stop() {
      stopped = true;
      await loop;
      held.close();
    },
  };
}

/** Returns the mean of the numbers that are finite, or `NaN`. */
export function mean(values) {
  const v = values.filter(Number.isFinite);
  return v.length ? v.reduce((a, b) => a + b, 0) / v.length : Number.NaN;
}

/** Returns the least-squares slope of `y` against `x`. */
export function slope(xs, ys) {
  const n = xs.length;
  if (n < 2) return 0;
  const mx = mean(xs);
  const my = mean(ys);
  let num = 0;
  let den = 0;
  for (let i = 0; i < n; i += 1) {
    num += (xs[i] - mx) * (ys[i] - my);
    den += (xs[i] - mx) ** 2;
  }
  return den === 0 ? 0 : num / den;
}

/** Collects verdicts of one check and prints them as a table, then PASS or FAIL. */
export class Report {
  /** Starts a report for the check with the given title and prints the load of the machine. */
  constructor(title) {
    this.title = title;
    this.rows = [];
    this.ok = true;
    this.loadStart = os.loadavg();
    console.log(`== ${title}`);
    console.log(`machine: ${os.cpus().length} cores, ${os.cpus()[0].model}, ${os.platform()} ${os.release()}, node ${process.version}`);
    console.log(`load average at start (1/5/15 min): ${this.loadStart.map((v) => v.toFixed(2)).join(' ')}`);
    console.log(`logs and results: ${OUT}`);
  }

  /** Records and prints one criterion with the measured figure. */
  criterion(name, pass, figure) {
    this.rows.push({ name, pass, figure });
    if (!pass) this.ok = false;
    console.log(`  [${pass ? 'ok' : 'FAIL'}] ${name}: ${figure}`);
  }

  /** Prints an informational line that does not influence the verdict. */
  info(text) {
    console.log(`  [info] ${text}`);
  }

  /** Prints the final line and returns the process exit code. */
  finish() {
    const end = os.loadavg();
    console.log(`load average at end: ${end.map((v) => v.toFixed(2)).join(' ')}`);
    console.log(`${this.title}: ${this.ok ? 'PASS' : 'FAIL'}`);
    fs.writeFileSync(path.join(OUT, `${this.title.split(' ')[0]}-result.json`), JSON.stringify({ title: this.title, ok: this.ok, rows: this.rows, loadStart: this.loadStart, loadEnd: end }, null, 2));
    return this.ok ? 0 : 1;
  }
}

/** Runs a check function, prints an unexpected error as a FAIL, and exits with the verdict. */
export async function main(check) {
  let code = 1;
  try {
    code = await check();
  } catch (error) {
    console.log(`  [FAIL] the check itself stopped: ${error.stack ?? error}`);
  }
  runCleanups();
  process.exit(code);
}

/** Returns a short hash of a string, to name things in logs without printing them. */
export const shortHash = (text) => createHash('sha256').update(text).digest('hex').slice(0, 8);
