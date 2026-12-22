# Server-sent events

`#[sse("sse")]` streams one event each second; the page at `/` reads them with `EventSource`.

NestJS sample: `28-sse`.

## Run it

Inside `examples`:

```bash
cargo run -p sse
cargo test -p sse
```

## Try it

```console
$ curl -sN -m 2.5 localhost:3000/sse
id: 1
data: {"hello":"world"}

id: 2
data: {"hello":"world"}

id: 3
data: {"hello":"world"}
```
