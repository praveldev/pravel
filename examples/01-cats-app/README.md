# Cats

A module, a controller, a provider, a guard, an interceptor, an exception filter, lifecycle hooks and URI versions. The database is a stand-in in memory.

NestJS sample: `01-cats-app`.

## Run it

Inside `examples`:

```bash
cargo run -p cats-app
cargo test -p cats-app
```

## Try it

```console
$ curl -s localhost:3000/cats -H 'content-type: application/json' -d '{"name":"Tom","age":3}'
{"data":{"age":3,"id":1,"name":"Tom"}}
$ curl -s localhost:3000/cats/1
{"error":"Forbidden","message":"Forbidden resource","statusCode":403}
$ curl -s localhost:3000/v2/cats/1 -H 'x-role: reader'
{"data":"Tom is 3 years old"}
```
