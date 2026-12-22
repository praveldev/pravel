# Health checks

`pravel-terminus`: memory, disk and a custom indicator at `GET /health`. A check that is down gives 503.

NestJS sample: none in `sample`; see [nestjs/terminus](https://github.com/nestjs/terminus).

## Run it

Inside `examples`:

```bash
cargo run -p health
cargo test -p health
```

## Try it

```console
$ curl -s localhost:3000/health
{"status":"ok","info":{"memory_rss":{"responseTime":0,"status":"up"},"queue":{"responseTime":0,"status":"up"},"storage":{"responseTime":0,"status":"up"}},"error":{},"details":{"memory_rss":{"responseTime":0,"status":"up"},"queue":{"responseTime":0,"status":"up"},"storage":{"responseTime":0,"status":"up"}}}
```

Started with `QUEUE_DOWN=1 cargo run -p health`:

```console
$ curl -s localhost:3000/health
{"details":{"memory_rss":{"responseTime":0,"status":"up"},"queue":{"message":"the queue does not answer","responseTime":0,"status":"down"},"storage":{"responseTime":0,"status":"up"}},"error":{"queue":{"message":"the queue does not answer","responseTime":0,"status":"down"}},"info":{"memory_rss":{"responseTime":0,"status":"up"},"storage":{"responseTime":0,"status":"up"}},"status":"error"}
```

The disk indicator is down when `/` is more than 99% full.
