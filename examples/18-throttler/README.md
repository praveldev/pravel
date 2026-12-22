# Rate limits

`pravel-throttler`: three requests a minute on every route, a stricter limit on `/cats/expensive`, none on `/cats/free`.

NestJS sample: none in `sample`; see [nestjs/throttler](https://github.com/nestjs/throttler).

## Run it

Inside `examples`:

```bash
cargo run -p throttler
cargo test -p throttler
```

## Try it

After three requests to `/cats`, the fourth is refused:

```console
$ curl -s localhost:3000/cats
["Tom"]
$ curl -si localhost:3000/cats
HTTP/1.1 429 Too Many Requests
content-type: application/json; charset=utf-8
retry-after: 60
content-length: 68
date: Tue, 22 Dec 2026 16:09:06 GMT

{"message":"ThrottlerException: Too Many Requests","statusCode":429}
```
