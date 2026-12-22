# Request scope

`Tenant` is created once for each request from the `x-tenant` header. A singleton does not become request-scoped by using it: the handler asks for it with `#[request_scoped]` and passes it on.

NestJS sample: none in `sample`.

## Run it

Inside `examples`:

```bash
cargo run -p request-scope
cargo test -p request-scope
```

## Try it

```console
$ curl -s localhost:3000/cats -H 'x-tenant: acme'
cats of acme (instance 1)
$ curl -s localhost:3000/cats -H 'x-tenant: globex'
cats of globex (instance 2)
$ curl -s localhost:3000/cats
{"error":"Bad Request","message":"x-tenant is missing","statusCode":400}
```
