# Application context

Modules, providers and lifecycle hooks without a server, for a command-line program or a job.

NestJS sample: `18-context`.

## Run it

Inside `examples`:

```bash
cargo run -p context
cargo run -p context -- 10 32
cargo test -p context
```

## Try it

```console
$ cargo run -q -p context
15
$ cargo run -q -p context -- 10 32
42
```

There is no HTTP route here, so there is nothing to call with curl.
