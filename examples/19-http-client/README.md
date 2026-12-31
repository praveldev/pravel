# HTTP client

`pravel-http-client`: `CatsService` calls another service, and reads its answer into a `#[dto(request, response)]` of `pravel-validation`, which the route then returns. So that nothing outside is needed, the application plays that service itself at `/upstream`; `CAT_API_URL` points elsewhere. The test uses a fake client and sends nothing.

NestJS sample: none in `sample`; it is the job of `@nestjs/axios`.

## Run it

Inside `examples`:

```bash
cargo run -p http-client
cargo test -p http-client
```

## Try it

```console
$ curl -s localhost:3000/cats/7
{"id":7,"name":"Cat number 7"}
```
