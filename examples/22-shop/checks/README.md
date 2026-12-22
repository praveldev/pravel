# Hardening checks of the shop

The hardening checks of the shop. They need Node 22 (no packages), Docker with the
PostgreSQL container of the specification, and a release build of `shop` and `fulfilment`. They are a release check, not a
CI job: a shared runner cannot give stable latencies.

| Script | Check | Time |
|---|---|---|
| `h1_load_memory.mjs` | H1 load and H2 memory | 4.5 min |
| `h3_shutdown.mjs` | H3 shutdown under load | 1 min |
| `h4_database.mjs` | H4 the database goes away and returns | 1 min |
| `h4_pause.mjs` | `docker pause` instead of `docker stop`; observes, does not judge | 1.5 min |
| `h5_slow_clients.mjs` | H5 slow clients | 4 min |
| `h6_fulfilment.mjs` | H6 the other service goes away and returns | 1 min |

```bash
export CARGO_TARGET_DIR=...            # where the release build goes; default: target/ of the examples workspace
node 22-shop/checks/h3_shutdown.mjs
```

Each script builds the two programs (`cargo build --release -p shop --bins`), starts them on free ports, makes a database
of its own in the container, prints figures, ends with `PASS` or `FAIL` (exit status 0 or 1), and removes its processes and
its database, also after a failure. `H4` stops and starts the container `pravel-shop-db`, which must have been made without
`--rm`; nothing else is touched.

The load generator is part of `lib.mjs`. It sends at a fixed rate and measures each latency from the planned start of the
request, so a stalled server shows in the figures. It also reports its own lateness. Choose rates with headroom, and look
at the load average that each script prints at the start and at the end.

| Variable | Meaning |
|---|---|
| `CHECKS_OUT` | Directory for logs and results (default: a new directory in the temporary directory) |
| `PG_CONTAINER`, `PG_BASE` | Container name, and `postgres://user:password@host:port` of its published port |
| `H1_RATE`, `H1_SECONDS`, `H1_IDLE`, `H1_ORDER_RATE` | Rate of `GET /products`, seconds of load, idle seconds, rate of orders |
| `H3_ROUNDS`, `H3_RATE` | Rounds and rate of orders |
| `H4_AWAY`, `H4_RATE`, `H4P_PAUSE` | Seconds away, rate, seconds paused |
| `H5_N`, `H5_HEADER_TIMEOUT` | Connections of each kind, expected header timeout in seconds (60) |
| `H6_AWAY`, `H6_RATE` | Seconds away and rate of orders |
