# Microservices

A service of message and event handlers on TCP, an HTTP gateway that calls it through `ClientProxy`, and a hybrid application that does both in one process. The payloads are declared with `#[dto(request, response)]` of `pravel-validation`, because one side writes them and the other reads them.

NestJS sample: `03-microservices`.

## Run it

Inside `examples`:

```bash
cargo run -p microservices --bin math_service   # first terminal
cargo run -p microservices --bin math_gateway   # second terminal
cargo run -p microservices --bin math_hybrid    # or this one alone
cargo test -p microservices
```

## Try it

With the service and the gateway:

```console
$ curl -s localhost:3000/sum/2/4
6
$ curl -s localhost:3000/divide/1/0
{"error":{"code":"DIVISION_BY_ZERO","message":"cannot divide 1 by 0"},"message":"cannot divide 1 by 0","statusCode":400}
```

With the hybrid application:

```console
$ curl -s localhost:3000/math/sum/1/2
3
```

`MATH_HTTP_PORT` (3000), `MATH_SERVICE_HOST` (`127.0.0.1`) and `MATH_SERVICE_PORT` (3001) change the addresses.
