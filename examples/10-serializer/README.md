# Serializer

Fields are hidden and renamed with `#[exclude]` and `#[expose(name = "..")]`. `@Transform` has no attribute of pravel, so the role is written with `#[serde(serialize_with = "..")]`. A rule that depends on the request, here who may see the email, is an interceptor. The `x-role` header stands in for real authentication: never trust it in an application.

NestJS sample: `21-serializer`.

## Run it

Inside `examples`:

```bash
cargo run -p serializer
cargo test -p serializer
```

## Try it

```console
$ curl -s localhost:3000/users/me
{"firstName":"Kamil","id":1,"lastName":"Mysliwiec","role":"admin"}
$ curl -s localhost:3000/users/me -H 'x-role: admin'
{"id":1,"firstName":"Kamil","lastName":"Mysliwiec","email":"kamil@example.com","role":"admin"}
```

The order of the keys changes when the interceptor edits the answer.
