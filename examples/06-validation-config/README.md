# Settings and validation

`pravel-config` reads `APP_NAME` and `MAX_USERS` into a struct; `#[derive(Validate)]` of `pravel-validation` checks the body before the handler runs.

NestJS sample: none matches alone; `35-zod-validation` covers validation.

## Run it

Inside `examples`:

```bash
cargo run -p validation-config
cargo test -p validation-config
```

## Try it

```console
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"Ada","email":"ada@example.com","age":36}'
Users: welcome Ada (ada@example.com), user 1
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"","email":"no","age":7}'
{"error":"Bad Request","message":["name should not be empty","email must be an email","age must not be less than 18"],"statusCode":400}
```
