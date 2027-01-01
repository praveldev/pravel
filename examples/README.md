# Examples

Small, complete applications, each about one topic, in the manner of the [`sample` folder of NestJS](https://github.com/nestjs/nest/tree/master/sample). Each folder has its own README and its own tests.

Request and response types are declared with `#[dto]` of `pravel-validation`. All other data, such as the claims of a token, the data of a job or the messages between the services of the shop, is declared with `#[interface]`, and a table with `#[entity]`. No sample names `serde`, `serde_json` or `schemars`; `10-serializer` shows the attributes that shape the JSON.

```bash
cd examples
cargo run -p cats-app      # the name is the folder without its number
cargo test --workspace     # no server is needed; the database tests of the shop are left out
```

The programs that serve HTTP listen on port 3000. Set `PORT` to change it (the microservices and the shop have variables of their own, and the chat takes ports as arguments).

The examples use the framework of this checkout, through the `[patch]` section of [`Cargo.toml`](Cargo.toml). An application of your own does not need that section.

## The list

| Example | Topic | NestJS sample |
|---|---|---|
| [01-cats-app](01-cats-app) | Modules, controllers, providers, guards, interceptors, filters, lifecycle | `01-cats-app` |
| [02-gateways](02-gateways) | A WebSocket gateway and a page | `16-gateways-ws`; the messages of `02-gateways`, which uses socket.io |
| [03-microservices](03-microservices) | A service on TCP, an HTTP gateway, a hybrid application | `03-microservices` |
| [04-orm](04-orm) | Users CRUD on a database (`pravel-orm`) | `05-sql-typeorm`; also the job of `07-sequelize` |
| [05-openapi](05-openapi) | OpenAPI document and Swagger UI | `11-swagger` |
| [06-validation-config](06-validation-config) | Typed settings and validated bodies | No single sample. `35-zod-validation` covers validation |
| [07-context](07-context) | An application without a server | `18-context` |
| [08-auth-jwt](08-auth-jwt) | Login, a global guard, a public route | `19-auth-jwt` |
| [09-cache](09-cache) | Cached answers and values | `20-cache` |
| [10-serializer](10-serializer) | Hiding fields of an answer | `21-serializer` |
| [11-dynamic-modules](11-dynamic-modules) | A configurable module | `25-dynamic-modules` |
| [12-queues](12-queues) | Background jobs | `26-queues` |
| [13-scheduling](13-scheduling) | Cron, interval, timeout | `27-scheduling` |
| [14-sse](14-sse) | Server-sent events | `28-sse` |
| [15-event-emitter](15-event-emitter) | Events inside the process | `30-event-emitter` |
| [16-cqrs](16-cqrs) | Commands, queries, events, a saga | None in `sample`; see [nestjs/cqrs](https://github.com/nestjs/cqrs) |
| [17-health](17-health) | A health route | None in `sample`; see [nestjs/terminus](https://github.com/nestjs/terminus) |
| [18-throttler](18-throttler) | Rate limits | None in `sample`; see [nestjs/throttler](https://github.com/nestjs/throttler) |
| [19-http-client](19-http-client) | Calling another service | None in `sample`; `@nestjs/axios` |
| [20-request-scope](20-request-scope) | A provider for each request | None in `sample` |
| [21-ws-cluster](21-ws-cluster) | A chat on two nodes, with Redis or in memory | None in `sample` |
| [22-shop](22-shop) | A larger application on PostgreSQL | None in `sample` |

## NestJS samples without a counterpart

| NestJS sample | Why |
|---|---|
| `04-grpc` | There is no gRPC transport |
| `06-mongoose`, `13-mongo-typeorm`, `14-mongoose-base` | There is no MongoDB integration: `pravel-orm` is for SQL |
| `08-webpack`, `09-babel-example`, `34-hmr-esm` | Tooling of JavaScript builds. A Rust program is compiled by Cargo |
| `10-fastify` | There is one HTTP platform, Axum |
| `12-graphql-schema-first`, `22-graphql-prisma`, `23-graphql-code-first`, `31-graphql-federation-code-first`, `32-graphql-federation-schema-first`, `33-graphql-mercurius` | GraphQL is not supported |
| `15-mvc`, `17-mvc-fastify` | There is no view engine and no `@Render` |
| `24-serve-static` | There is no static file module. A route can return a file, as `14-sse` does with its page |
| `29-file-upload` | File uploads (multipart, `FileInterceptor`) are not supported yet |
| `36-valibot-serializer` | Valibot is a JavaScript library. See `10-serializer` |
| `37-outbox` | There is no outbox package |
| `38-webhooks` | There is no webhooks package |
| `39-file-storage` | There is no storage package, and no file upload |
