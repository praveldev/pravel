# Login with a JWT

`pravel-auth`: password hashes, a token from `POST /auth/login`, a global `AuthGuard` and one public route. The body and the answers are declared with `#[dto]` of `pravel-validation`, and an empty name or password is a 400; the claims of the token are an `#[interface]`. Accounts: `john` / `changeme` and `maria` / `guess`.

NestJS sample: `19-auth-jwt`.

## Run it

Inside `examples`:

```bash
cargo run -p auth-jwt
cargo test -p auth-jwt
```

## Try it

```console
$ curl -s localhost:3000/auth/profile
{"message":"Unauthorized","statusCode":401}
$ TOKEN=$(curl -s localhost:3000/auth/login -H 'content-type: application/json' -d '{"username":"john","password":"changeme"}' | sed 's/.*"access_token":"\([^"]*\)".*/\1/')
$ curl -s localhost:3000/auth/profile -H "authorization: Bearer $TOKEN"
{"sub":"1","username":"john"}
```

`JWT_SECRET` sets the key, at least 32 bytes. Without it the sample uses a key that is written in its code: never do that in an application of your own.
