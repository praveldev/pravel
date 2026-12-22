# CQRS

`pravel-cqrs`: the command `KillDragon` publishes an event, a saga answers it with the command `DropItem`, and a query reads the result.

NestJS sample: none in `sample`; the idea is that of the example of [nestjs/cqrs](https://github.com/nestjs/cqrs).

## Run it

Inside `examples`:

```bash
cargo run -p cqrs
cargo test -p cqrs
```

## Try it

```console
$ curl -si -X POST localhost:3000/heroes/1/kill | head -n 1
HTTP/1.1 201 Created
$ curl -s localhost:3000/heroes/1/items
["Ancient sword"]
```
