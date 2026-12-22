# Cache

`pravel-cache`: `CacheInterceptor` keeps the answer of a route for five seconds, and `Cache::wrap` keeps a computed value.

NestJS sample: `20-cache`.

## Run it

Inside `examples`:

```bash
cargo run -p cache
cargo test -p cache
```

## Try it

```console
$ curl -si localhost:3000/items
HTTP/1.1 200 OK
x-cache: MISS
content-type: text/html; charset=utf-8
content-length: 18
date: Tue, 22 Dec 2026 16:08:53 GMT

list made by run 1
$ curl -si localhost:3000/items | grep -e x-cache -e list
x-cache: HIT
list made by run 1
$ curl -s localhost:3000/items/3/price
300
```
