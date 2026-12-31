# OpenAPI

A cats API with its OpenAPI 3.1 document (`pravel-openapi`). The types are declared with `#[dto]` of `pravel-validation` with its feature `openapi`, so their rules are checked and are in the document too. The `///` comments of handlers and fields become the descriptions.

NestJS sample: `11-swagger`.

## Run it

Inside `examples`:

```bash
cargo run -p openapi
cargo test -p openapi
```

## Try it

Swagger UI is at http://localhost:3000/api, the document at `/api-json`.

```console
$ curl -s localhost:3000/cats -H 'content-type: application/json' -d '{"name":"Tom","age":3,"breed":"Siamese"}'
{"id":1,"name":"Tom","age":3,"breed":"Siamese"}
$ curl -s localhost:3000/api-json | head -n 6
{
  "components": {
    "schemas": {
      "Cat": {
        "description": "A stored cat.",
        "properties": {
```
