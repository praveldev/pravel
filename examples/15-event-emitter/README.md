# Event emitter

`pravel-event-emitter`: `POST /orders` emits `order.created`, and a listener in another class receives it.

NestJS sample: `30-event-emitter`.

## Run it

Inside `examples`:

```bash
cargo run -p event-emitter
cargo test -p event-emitter
```

## Try it

```console
$ curl -s localhost:3000/orders -H 'content-type: application/json' -d '{"name":"coffee"}'
1
$ curl -s localhost:3000/orders/heard
["order 1: coffee"]
```
