![Pravel.dev: structured server applications, checked by the Rust compiler](https://raw.githubusercontent.com/praveldev/pravel/main/assets/banner.png)

# Pravel.dev

[![CI](https://github.com/praveldev/pravel/actions/workflows/ci.yml/badge.svg)](https://github.com/praveldev/pravel/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

**The structure of NestJS, checked by the Rust compiler.**

pravel is a framework for server-side applications in Rust. This is a complete one:

```rust,no_run
use pravel::prelude::*;

/// A provider.
#[injectable]
impl GreetingService {
    /// Builds the greeting. Fails with 400 when the name is too long.
    pub fn greet(&self, name: &str) -> Result<String> {
        if name.len() > 20 {
            return Err(BadRequestException::new("The name is too long").into());
        }
        Ok(format!("Hello, {name}!"))
    }
}

/// A controller. Its fields are its dependencies.
#[controller("hello")]
impl GreetingController {
    fn constructor(greetings: GreetingService);

    /// Handles `GET /hello/:name`. `name` is in the path, so it is the path parameter. Fails when the service rejects
    /// the name.
    #[get(":name")]
    pub async fn hello(name: String) -> Result<String> {
        self.greetings.greet(&name)
    }
}

/// The root module.
#[module(controllers = [GreetingController], providers = [GreetingService])]
pub struct AppModule;

/// Serves the application on port 3000 until Ctrl+C or SIGTERM.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    let mut app = Factory::create::<AppModule>().await?;
    app.enable_shutdown_hooks();
    app.listen(3000).await
}
```

If you know NestJS, you have just read Rust. Now forget `providers = [GreetingService]`. NestJS would tell you when the application starts. Here it does not build (error shortened):

```text
error[E0277]: this module does not provide `GreetingService`
   --> src/main.rs:33:25
    |
 33 | #[module(controllers = [GreetingController])]
    |                         ^^^^^^^^^^^^^^^^^^ `GreetingService` is not available here
    ...
    = note: add `GreetingService` to `providers`, or import a module that exports it
```

The same holds between modules. A provider belongs to its module, and others can use it only when the module exports it:

![Two pictures of CatsModule, which imports DatabaseModule. On the left DatabaseModule exports Database, and the project builds. On the right it does not export it, and the compiler answers: DatabaseModule does not export Database.](https://raw.githubusercontent.com/praveldev/pravel/main/assets/modules.png)

What happens to a request is fixed too, and it is the order of NestJS:

![The path of a request: middleware, guards, interceptors, pipes, the handler, the interceptors in reverse order, the response. An error after the middleware goes to the nearest matching exception filter.](https://raw.githubusercontent.com/praveldev/pravel/main/assets/pipeline.png)

> **Status: in development and not ready for production.** The code here is 0.3.0, and 0.2.0 is the version on crates.io. HTTP, the macros, configurable modules, custom decorators, middleware, versioning, event streams, request scope, microservices, `pravel-testing` and the CLI work. The counterparts of the NestJS packages are [repositories of their own](#extension-crates). The API may still change before 1.0: see the [changelog](CHANGELOG.md) and the [roadmap](#roadmap).

## Why I am building this

I have been writing software for 10 years, and I have built applications with NestJS. What I value most in it is that I can open a project I have never seen and know where to look. The module says what it owns. The controller receives, the service decides, the guard says no. Nobody on the team has to invent that, or defend it in a review.

The limit is what it stands on. With a few modules, my NestJS applications were fast. As they grew, they became slow, and the structure was not to blame: Node.js was. It runs your JavaScript on one thread, so one request that computes for a long time holds up all the others. To use more cores you run more processes or worker threads, each with its own memory. You can tune around that, but you cannot design it away from inside NestJS.

I also wanted a compiler that understands that structure as well as I do. TypeScript does not: a missing provider passes the build, and a DTO is a promise about data that nobody has checked yet.

Rust answers both. It compiles to native code without a garbage collector, one process serves requests on all cores, and the compiler can check the module graph. Rust has a different problem: every project is organised in its own way. Axum is an excellent web framework, but it handles HTTP and leaves the shape of your application to you. Two Rust services written by two teams can have nothing in common except the language, and that makes them hard to maintain.

So I kept the structure and changed the language. pravel is not a web framework and does not replace Axum. It runs on it, and gives the application around it a shape that thousands of developers already know.

### Why it matters more now

[90% of respondents](https://cloud.google.com/blog/products/ai-machine-learning/announcing-the-2025-dora-report) to Google's 2025 DORA survey use AI at work. Code is written faster than anyone can read it, and an assistant without a structure to follow can invent a new one with every prompt.

Rust use is growing at the same time, from [14.8%](https://survey.stackoverflow.co/2025/technology/) of respondents in the 2025 Stack Overflow survey to [18%](https://survey.stackoverflow.co/2026/technology/data/languages) in 2026. More Rust, written faster, with no shared structure: that is the code we will have to maintain.

pravel gives people and assistants the same two things:

- **One place for everything.** Generated code has the same shape as yours, so you review what it does, not how it is organised.
- **An answer in seconds.** Forget a provider, or use one that a module does not export, and the compiler names the type and suggests the fix. An assistant can correct itself before you look.

### What you gain, and what it costs

| | NestJS | pravel |
|---|---|---|
| Missing or non-exported provider | Error at startup | Compile error |
| Circular dependency | Error at startup, or `forwardRef` | Compile error |
| Body of the wrong type | Reaches the handler, unless you add a `ValidationPipe` | 400, before the handler runs. Rules of a DTO: `#[derive(Validate)]` or `impl Validate`, checked by the type of the parameter |
| A service that can fail | Not visible in its signature | Returns `Result` |
| CPU cores | One thread runs your code; more cores need more processes or workers | One process uses all cores |
| What you deploy | Node.js and `node_modules` | One native binary |

Rust takes longer to learn and to compile, and the NestJS ecosystem is far larger. If you depend on npm packages or need something stable today, stay with NestJS.

### Speed compared with NestJS

The same application in both, with a guard that reads metadata, an interceptor, `ParseIntPipe`, a service and a small JSON answer. Both give the same answers, errors included. NestJS 12.7 runs on Express, on Fastify, and on Fastify with one process per core. The last one is the fair comparison, because pravel uses all cores in one process.

![Four bar charts of Pravel and NestJS. Everything at once: 89,664 requests per second against 32,447 on 8 processes. Memory after that test: 34 MiB against 1,550. Light route: 118,889 against 107,874. One row from PostgreSQL: 12,128, where one Fastify process reaches 14,288.](https://raw.githubusercontent.com/praveldev/pravel/main/assets/speed.png)

All the numbers of the charts are in the tables:

| Measured | pravel | NestJS, Fastify, 8 processes | NestJS, Fastify | NestJS, Express |
|---|---|---|---|---|
| Light route, 64 connections (req/s) | 118,889 | 107,874 | 38,940 | 13,407 |
| Light route, p99 latency | 0.85 ms | 2.9 ms | 2.5 ms | 8.8 ms |
| CPU-bound route, 16 connections (req/s) | 5,847 | 3,718 | 617 | 597 |
| Light route while 2 connections ask for the CPU-bound one (req/s) | 103,557 | 97,139 | 12,821 | 5,389 |
| Startup, until the first answer | 11 ms | 0.72 s | 0.28 s | 0.26 s |
| Light route with 100 more modules (req/s) | 119,612 | 109,931 | 39,498 | 13,405 |

The [extension crates](#extension-crates) against the NestJS packages they stand for, in requests per second unless said otherwise. The best value of each row is bold:

| Measured | pravel | NestJS, Fastify, 8 processes | NestJS, Fastify | NestJS, Express |
|---|---|---|---|---|
| Settings, validation, tokens, limits and a cache at once | **89,664** | 32,447 | 13,155 | 6,543 |
| Validation of a nested body | **116,883** | 70,703 | 20,790 | 9,775 |
| Token and role | **117,468** | 68,449 | 19,452 | 8,727 |
| Rate limit, 10,000 clients | **117,893** | 106,443 | 35,682 | 12,711 |
| Cached answer, in memory | 98,083 | **101,941** | 34,848 | 12,703 |
| Cached answer, in Redis | **34,600** | 22,036 | 11,784 | 7,058 |
| Command and query | **119,274** | 108,882 | 43,130 | 13,769 |
| Event to 10 listeners | **115,777** | 112,217 | 44,270 | 13,912 |
| Request over Redis to a second service | **25,486** | | 21,548 | |
| Request over NATS to a second service | **33,417** | 10,801 | 21,603 | |
| PostgreSQL, one row by key | 12,128 | 9,509 | **14,288** | 7,338 |
| PostgreSQL, 50 rows | **10,421** | 8,729 | 8,419 | 5,433 |
| PostgreSQL, insert | 9,828 | 9,208 | **12,140** | 7,523 |
| Queue in Redis, one job at a time (jobs/s) | **2,056** | | 1,561 | |
| Queue in Redis, 50 jobs at a time (jobs/s) | **15,623** | | 13,050 | |

What a server needs for that:

| Measured | pravel | NestJS, Fastify, 8 processes | NestJS, Fastify | NestJS, Express |
|---|---|---|---|---|
| Memory at rest | **3.9 MiB** | 1,002 MiB | 112 MiB | 110 MiB |
| Memory after the light route | **6.6 MiB** | 1,129 MiB | 132 MiB | 197 MiB |
| Memory after the application with all of it at once | **34 MiB** | 1,550 MiB | 251 MiB | 290 MiB |
| CPU time for a request, light route | 32 µs | 46 µs | **26 µs** | 83 µs |
| CPU time for a request, application with all of it at once | **56 µs** | 203 µs | 86 µs | 193 µs |

Medians of 3 rounds of 2 seconds, on one Apple M1 Pro (8 cores, 32 GB) with Node.js 22, on 2026-12-22, shortly before version 0.1.0. An empty cell was not measured. Other programs ran on the machine at the time. These are measurements of the author: the two applications and the raw results are not in this repository yet, so nobody else has repeated them.

How to read them:

- **NestJS on one thread is faster at reading and writing one row in PostgreSQL**, by 18 and 24 percent. sqlx, below pravel, asks a connection whether it is alive each time it goes back to the pool, one more round trip for each query.
- Differences below about 10 percent say little: events and the cache in memory are a tie with 8 processes of NestJS.
- For a small answer, pravel spends more CPU time on a request than one Fastify process, because its work is spread over threads. The more an application does for a request, the more this turns around.
- The row with 2 slow connections is where one thread hurts: a single Fastify process drops from about 39,000 to 13,000 requests per second when a few slow requests run beside the fast ones.
- One hundred more modules change neither the throughput nor the startup of pravel, because the module graph is resolved at compile time.
- The load generator ran on the same 8 cores as the server. The light routes of pravel all end near 118,000 requests per second with cores to spare, so this is probably the limit of the generator and not of pravel.
- PostgreSQL, Redis and NATS ran in Docker on macOS, where each call crosses a virtual machine. An application that mostly waits for a database gains little.
- The memory of 8 processes counts the pages they share more than once.
- The two sides do not always do the same work below the application: they use different database drivers, Redis clients and queue protocols, and Express adds an `ETag` to each answer.
- The first row of the extensions varied most: its rounds were between 71,617 and 91,766 for pravel. Its lead is larger than that.
- Eight processes do not share memory, so each has a cache and rate limits of its own and an eighth of the connections to PostgreSQL. pravel has one of each.
- The rate limit was measured with 10,000 clients. One client that sends very many requests was not measured.

Compare figures from one run with each other, not with those of another machine.

pravel stays small on purpose: at most 25,800 lines for the framework itself, so that one person can read all of it in a few days. Databases, authentication and queues are not in it: they are [extension crates](#extension-crates) on top.

## Try it

pravel needs Rust 1.100 or newer.

Install the command. This is the only time you call Cargo yourself; after it you use the project through `pravel`, which runs Cargo underneath, so Rust and Cargo must stay installed:

```bash
cargo install --locked pravel-cli
pravel new my-app
cd my-app
pravel start
```

`pravel generate` also writes `provider <name> <feature>`, `guard <name> <feature>` and `resource <name>` (a module, a controller and a service with one route; with fields, as in `pravel generate resource products name:string:unique price:i64`, a table with its migration, DTOs, CRUD routes and a test, for `pravel-orm` and `pravel-validation`).

`pravel migration:create` writes a migration, `pravel migration:run`, `migration:revert` and `migration:show` apply, undo and list them, and `pravel query` prints the rows of a statement that only reads (SQLite only so far). `pravel migration:generate` writes the migration for a changed entity, and `pravel schema:log`, `schema:sync` and `schema:drop` print or make changes without one (SQLite and PostgreSQL). `pravel start --watch` restarts the application when a source file changes, `pravel test` runs the tests, `pravel lint` and `pravel format` check the code (`lint` also warns about feature folders that use each other), `pravel check` does all three checks at once and `pravel info` lists modules, classes and routes, and `pravel add` and `pravel remove` change the dependencies. `pravel update --skills` replaces the skills for AI assistants after an upgrade. `pravel add app` puts the application into a desktop window (`pravel-app`), and `pravel build desktop` makes its installers. `pravel <command> --help` lists every option. `pravel new` hides `Cargo.toml`, `Cargo.lock` and `target` in VS Code: `.vscode/settings.json` shows them again.

To use it in a project that you made by hand, add it to `Cargo.toml`:

```toml
[dependencies]
pravel = "0.3.0"
```

**Without macros.** Every macro has a hand-written form that uses the same public API, and both forms work together. To leave the macros out completely, add `default-features = false` to the `pravel` dependency.

## Standard features

Everything in this table is in this repository, except WebSockets.

| Area | NestJS | pravel |
|---|---|---|
| Modules | `@Module({ imports, controllers, providers, exports })` | `#[module(..)]` with the same four lists |
| Configurable modules | `ConfigurableModuleBuilder`, `forRoot`, `forRootAsync` | `ModuleOptions` and `OptionsModule`: a module with a type parameter, and a marker type for each set of options |
| Module paths | `RouterModule.register()` | `RouterModule`, `Routes` and `RouteTree` |
| Providers | `@Injectable()`, `useClass`, `useValue`, `useFactory`, `useExisting` | `#[injectable]`, `use_class`, `use_value`, `use_factory`, `use_existing`. A trait can be the token: `provide: dyn Clock` |
| Request scope | `Scope.REQUEST`, `@Inject(REQUEST)` | `#[injectable(scope = REQUEST)]`, `RequestProvider<T>`, `#[request_scoped]` and `#[context]` |
| Routes | `@Controller()`, `@Get()`, `@Post()`, `@Put()`, `@Patch()`, `@Delete()`, `@All()`, `@Options()`, `@Head()`, `@Sse()`, `@HttpCode()` | `#[controller]`, `#[get]`, `#[post]`, `#[put]`, `#[patch]`, `#[delete]`, `#[all]`, `#[options]`, `#[head]`, `#[sse]`, `#[http_code]` |
| Handler arguments | `@Param()`, `@Query()`, `@Body()`, `@Headers()`, `@Req()`, `createParamDecorator` | A parameter without an attribute (`id: i64, dto: UpdateCatDto`), `#[param]`, `#[query]`, `#[body]`, `#[header]`, `#[context]`, `#[current_user]` (a function of your own, by its name) or `#[custom(..)]` |
| Custom decorators | `applyDecorators()`, `SetMetadata()` | A function that returns `Decorators`, used with `#[apply]`; `#[route]` for a route of your own kind |
| Middleware | `NestMiddleware`, `MiddlewareConsumer` | `Middleware`, with its dependencies, and the `middleware` key of `#[module]` |
| Guards | `CanActivate`, `@UseGuards()` | `CanActivate`, `#[use_guards]` |
| Interceptors | `NestInterceptor`, `@UseInterceptors()` | `Interceptor`, `#[use_interceptors]` |
| Pipes | `PipeTransform`, `@UsePipes()`, `ParseIntPipe`, `ParseBoolPipe`, `DefaultValuePipe`, `ParseArrayPipe` | `PipeTransform`, `#[use_pipes]`, `ParseIntPipe`, `ParseBoolPipe`, `DefaultValuePipe`, `ParseArrayPipe`, `DeserializePipe`. A typed parameter (`f64`, an enum, `Uuid`) replaces `ParseFloatPipe`, `ParseEnumPipe` and `ParseUUIDPipe` |
| Exception filters | `ExceptionFilter`, `@Catch()`, `@UseFilters()` | `ExceptionFilter` with an `Exception` type, `#[use_filters]` |
| Exceptions | `HttpException`, `NotFoundException` and the others | The same names, returned as `Err(..)` |
| Global components | `app.useGlobalGuards()` and the others, `APP_GUARD` and the others | `app.use_global_guards()` and the others, `APP_GUARD` and the others |
| Metadata | `@SetMetadata()`, `Reflector`, `ExecutionContext` | `#[set_metadata]`, `Reflector`, `ExecutionContext` |
| Versioning | `enableVersioning()`, `@Version()`, `VERSION_NEUTRAL` | `enable_versioning(VersioningOptions)`, with versions in the URI, a header or `Accept`; `#[version]`, `VERSION_NEUTRAL` |
| Streams and files | `@Sse()`, `MessageEvent`, `StreamableFile` | `Reply::sse`, `MessageEvent`, `StreamableFile` |
| Lifecycle | `OnModuleInit`, `OnApplicationBootstrap`, `OnModuleDestroy`, `BeforeApplicationShutdown`, `OnApplicationShutdown` | Methods of the class, `async fn on_module_init()` and the others, and graceful shutdown |
| Global modules | `@Global()` | `#[global]`, with the feature `global`; for what nearly every module needs |
| Data | Classes, `interface`, `@Exclude()`, `@Expose()` | `#[dto]`, `#[entity]`, `#[interface]`, `#[exclude]`, `#[expose]`: an application names neither serde nor schemars |
| Application | `NestFactory.create()`, `createApplicationContext()`, `setGlobalPrefix()` with `exclude`, `httpsOptions` | `Factory::create()`, `create_application_context()`, `set_global_prefix()` and `set_global_prefix_excluding()`, `set_https_options()` with the feature `tls` |
| Microservices | `@MessagePattern()`, `@EventPattern()`, `@Payload()`, `@Ctx()` | `#[message_pattern]`, `#[event_pattern]`, `#[payload]`, `#[ctx]`, with the feature `microservices` |
| Client address and raw body | `@Ip()`, `rawBody` | `ctx.extension::<SocketAddr>()`, `HttpRequest::take_body` |
| CORS, compression | `app.enableCors()`, `helmet()` | Tower layers, and plain Axum routes, through `map_router` |
| WebSockets | `@WebSocketGateway()` | The crate [`pravel-websockets`](https://github.com/praveldev/websockets), with rooms, several nodes and recovery after a reconnect |

A request goes through these steps in the same order as in NestJS:

```text
Request
  → Tower layers (map_router)
  → Middleware              modules nearer the root first, then the order of the bindings
  → Guards                  global → controller → method
  → Interceptors, before    global → controller → method
  → Pipes                   global → controller → method → parameter
  → Handler
  → Interceptors, after     method → controller → global
  → Response

An error from middleware goes to the global exception filters. An error after the middleware goes to the nearest
matching exception filter:
                            method → controller → global
```

## Extension crates

| NestJS | Crate | What it does |
|---|---|---|
| `@nestjs/config` | [`pravel-config`](https://github.com/praveldev/config) | Settings from `.env` and the environment as a typed struct |
| `class-validator` | [`pravel-validation`](https://github.com/praveldev/validation) | `#[dto]` and `#[derive(Validate)]` |
| `@nestjs/terminus` | [`pravel-terminus`](https://github.com/praveldev/terminus) | Health checks |
| `@nestjs/schedule` | [`pravel-schedule`](https://github.com/praveldev/schedule) | Cron jobs, intervals, timeouts |
| `@nestjs/event-emitter` | [`pravel-event-emitter`](https://github.com/praveldev/event-emitter) | Events inside the process |
| `@nestjs/passport`, `@nestjs/jwt` | [`pravel-auth`](https://github.com/praveldev/auth) | Tokens, a global guard, roles, password hashing |
| `@nestjs/throttler` | [`pravel-throttler`](https://github.com/praveldev/throttler) | Rate limits |
| `@nestjs/swagger` | [`pravel-openapi`](https://github.com/praveldev/openapi) | OpenAPI document and Swagger UI |
| `@nestjs/axios` | [`pravel-http-client`](https://github.com/praveldev/http-client) | Calls to other services |
| `@nestjs/cache-manager` | [`pravel-cache`](https://github.com/praveldev/cache) | A cache, and an interceptor for answers |
| `@nestjs/cqrs` | [`pravel-cqrs`](https://github.com/praveldev/cqrs) | Commands, queries, events, sagas |
| `@nestjs/typeorm` | [`pravel-orm`](https://github.com/praveldev/orm) | PostgreSQL, MySQL and SQLite through SeaORM |
| `@nestjs/bullmq` | [`pravel-queue`](https://github.com/praveldev/queue) | Jobs in Redis or memory |
| `Transport.REDIS` | [`pravel-transport-redis`](https://github.com/praveldev/transport-redis) | Messages over Redis Pub/Sub |
| `Transport.NATS` | [`pravel-transport-nats`](https://github.com/praveldev/transport-nats) | Messages over NATS |
| `@nestjs/websockets` | [`pravel-websockets`](https://github.com/praveldev/websockets) | Gateways |
| none (Electron) | [`pravel-app`](https://github.com/praveldev/app) | A desktop window on Tauri; used on Linux, on macOS only its tests ran, Windows never tried |

Each crate has its own repository, outside the core, and the version of the pravel it belongs to. What needs a server has been tested with Redis 8, NATS 2 and PostgreSQL 17, on one machine. `pravel-orm` has only a small suite for MySQL 8.4. The README of each repository says what its crate does not do.

## What the compiler checks

| Mistake | Does it compile? |
|---|---|
| A provider is missing | No |
| A provider comes from a module that does not export it | No |
| Two providers, or two modules, need each other | No. There is no `forwardRef` |
| Two sources of one type: two imports, or an import and the module's own `providers` | No, when something in the module needs that type |
| A class without `#[injectable]` in `providers` or `controllers` | No, unless it is a controller whose `#[controller]` block contains `fn constructor(..);` or `new` |
| A guard in `#[use_interceptors]`, or a pipe whose result does not fit the parameter | No |
| `#[param("ide")]` on the path `/cats/:id` | **Yes**, but the application does not start: `init` and `listen` return an error that names the handler and the parameter |
| A controller that no module lists | **Yes.** It has no routes, as in NestJS |
| A constructor `new` on a class whose struct has `#[injectable]` | **Yes**, but `new` is never called: the fields are injected without it. A block has `fn constructor(..);` or `new`, not both |
| `DbModule<Marker>` where `Marker` does not implement `ModuleOptions` | No |
| A class in `middleware = [..]` that is not `Middleware` | No |
| A handler parameter whose source the macro cannot tell, such as two parameters for one body | No: the error names the parameter and the attribute to add |
| A singleton that asks for a request-scoped class | No: it takes `Arc<RequestProvider<T>>` or receives the value as an argument |
| Two routes of one method and path that answer the same version, or `#[version]` without `enable_versioning` | **Yes**, but `init` and `listen` return a duplicate route error |

You do not register lifecycle hooks: a method named like one, such as `on_module_init`, in a block of a class is a hook, and `#[module]` finds it. In a block without an attribute such a method never runs; `pravel lint` warns about it. In a hand-written module, some mistakes are not found, such as a hook that is never registered.

Duplicate and invalid routes are found when the application starts. A controller listed in two modules counts as a duplicate. To see whether a controller is registered, look for its routes in the startup log.

## Differences from NestJS

| NestJS | pravel |
|---|---|
| Handlers and services throw | They return `Result`: `Err(NotFoundException::new("..").into())`. `?` passes an error on |
| The container finds dependencies when the application starts | The compiler finds them. They are the parameters of `fn constructor(..);`, which the macro turns into fields, or the parameters of `new`, which may be `async` and may fail |
| With two sources of one type, the module's own provider or the first import wins | It does not compile |
| `exports` may contain a module | `exports` lists types only |
| Several `@UseGuards()` on one class or method | One `#[use_guards(A, B)]` that lists all guards |
| Providers are shared objects | Providers live in `Arc`, a shared pointer. Mutable state needs a lock |
| `applyDecorators(..)` and custom decorators | A function that returns `Decorators`, written `#[apply(roles(&["admin"]))]`. A guard with dependencies is not part of it: register it with `APP_GUARD` and read the metadata that the decorator sets. A function that returns a `ParamSource`, written by its name, `#[current_user]`, is `createParamDecorator`; `#[custom(..)]` is the general form |
| Every parameter has a decorator | A parameter without an attribute is the path parameter of its name, or the one query or body that is left. The explicit form is for pipes, headers and the context |
| `next.handle()` returns an RxJS `Observable` | It returns a future: write `next.handle().await` |
| `listen` resolves once the server is listening | It returns after shutdown |
| Shutdown waits for requests without a limit | It waits 10 seconds. Change it with `set_shutdown_timeout` |
| After the shutdown hooks, the process ends by the signal it received | `listen` returns and `main` ends normally, so the exit code is 0 |
| A filter that sets no status answers with 200 or 201 | It answers with the status of the exception, or 500 |
| The body is parsed before the guards | It is read when an argument needs it, so after the guards |
| Express picks the first matching route declared | The most specific path wins, so `/cats/mine` goes before `/cats/:id` in any order |
| Paths such as `/:from-:to` | A parameter takes a whole path segment |
| `NestMiddleware.use` and `configure(consumer)` | `Middleware.handle` and the `middleware` key of `#[module]`. It runs for requests that match a route, never for the others. A Tower layer from `map_router` sees every request, and its errors do not reach filters |
| Middleware errors reach global filters | They do, for middleware bound with `middleware = [..]` |
| Scope bubbling: a dependant of a request-scoped provider becomes request-scoped | It does not. A singleton receives the value as an argument, or takes the `RequestProvider` and the context |
| `forRoot({ url })` with a value computed in `main` | A module is built from types: the value comes from the marker, from a settings module or from the environment |
| With two matching versions the first route registered wins | The route that names the requested version wins, and routes that overlap fail `init` |
| `@All()` is every method | It covers GET, HEAD, POST, PUT, DELETE, PATCH and OPTIONS. A route of one method on the same path wins for that method |
| `app.get()` finds any provider | It finds those that the root module exports |

**Logs.** pravel logs through the `tracing` crate: mapped routes, unhandled errors, failing shutdown hooks. Nothing is printed until your application installs a subscriber, so the complete example above is silent. The sample does it in `main` with `tracing_subscriber::fmt().init()`, from the `tracing-subscriber` crate.

## Excluded on purpose

These do not exist, and will not, because they hide wiring from the compiler or need a runtime container:

- `isGlobal` of a configurable module: which modules are global is fixed when the application compiles
- `forwardRef`: a cycle between providers or modules does not compile
- `@Optional()`: a missing provider is an error
- String tokens: a token is a type, or `dyn Trait`
- Re-exporting a whole module: `exports` lists types
- `Scope.TRANSIENT` and `INQUIRER`
- Durable providers and `ContextIdStrategy`
- Scope bubbling: a singleton cannot hold a request-scoped value, so the provider tree is never rebuilt for a request

## Not supported yet

- `ModuleRef`, lazy-loaded modules and `DiscoveryService`
- File uploads (`FileInterceptor`, multipart) and `ParseFilePipe`
- `@Render`: there is no view engine. `@Redirect` and `@Header` are not attributes: a handler returns `Reply::http(..)` for a stream or a redirect, `Reply::with_header` sets a header, and `Reply::append_header` adds one, for example a second cookie
- Host routing, `Range` requests and HTTP/2
- `VersioningType.CUSTOM`: compute the version in a Tower layer, write it into a header and use `VersioningOptions::header`
- Middleware bound to one version, functional middleware and `@UseFilters` on a middleware
- Validation groups and the options of `ValidationPipe`.
- Axum extractors as handler arguments

## Roadmap

| Version | Outcome | State |
|---|---|---|
| 0.1.0 | Everything in [Standard features](#standard-features): modules, the request pipeline, macros with tests for their compile errors, microservices over TCP, `pravel-testing` and the CLI. With it, the 16 [extension crates](#extension-crates) | Released |
| 0.2.0 | A faster JSON body and fewer allocations; an application must be started by `#[pravel::main]`; limits on connections and on the body of a route; more generators, `check`, `info`, the commands for the database and Windows support in the CLI; desktop windows with [`pravel-app`](https://github.com/praveldev/app) | Released |
| 0.3.0 | Less to write: `#[interface]` in place of serde, lifecycle hooks in the class, `#[global]` modules, rows that answer without a derive, `#[column]` and `find(condition)` in [`pravel-orm`](https://github.com/praveldev/orm) | Next |
| 0.x | What real applications show to be missing or wrong. A minor version may break code; the [changelog](CHANGELOG.md) says how to change it | Later |
| 1.0 | Stable API | Only once a real application runs well on pravel and the API has been stable across several 0.x releases |

The extension crates each wrap an existing Rust library and live outside the core.

**Outside the core, on purpose.** These belong in separate crates or in your application:

- ORMs and database integration: [`pravel-orm`](https://github.com/praveldev/orm), or sqlx, SeaORM or Diesel yourself
- Authentication: [`pravel-auth`](https://github.com/praveldev/auth), or a guard of your own with `CanActivate`. OAuth is not there
- GraphQL
- WebSocket gateways: [`pravel-websockets`](https://github.com/praveldev/websockets)
- Queues, scheduling and caching: [extension crates](#extension-crates). Mail and storage are not there
- An in-process event bus: [`pravel-event-emitter`](https://github.com/praveldev/event-emitter)
- Transports other than TCP: [Redis](https://github.com/praveldev/transport-redis) and [NATS](https://github.com/praveldev/transport-nats)
- OpenTelemetry: use existing Tower layers

A dynamic container, lazy-loaded modules, durable providers and scope bubbling will be reconsidered after 1.0.

## Versions and dependencies

All pravel crates have one version and require the exact version of each other, so you cannot update one of them alone. Items that are marked `#[doc(hidden)]`, and the module `__private`, are for generated code and may change in any release.

Some types of other crates are part of the API, and a new major version of them is a new major version of pravel:

- **Axum.** `AxumAdapter::map_router` and `App::get_http_service` use `axum::Router`. pravel re-exports the crate as `pravel::axum`: use it for your layers, so that you do not need a dependency of your own on the same version. A breaking Axum release means a new major version of `pravel-platform-axum`, `pravel-testing` and `pravel`. Only code that uses `map_router` or `get_http_service` changes.
- **Tokio, http, bytes, serde and serde_json**, all at 1.x. `Bytes`, `Value`, `StatusCode`, `HeaderMap` and the other types of `http` are re-exported from `pravel`.
- **futures-core 0.3.** `Reply::sse` takes any `futures_core::Stream`, the trait that the whole ecosystem uses for streams. It has been unchanged since 2019.

## Examples

[examples](examples) has 22 applications, each about one topic, in the manner of the `sample` folder of NestJS: from the [cats application](examples/01-cats-app) over [login with a JWT](examples/08-auth-jwt), [a database](examples/04-orm), [queues](examples/12-queues) and [WebSockets](examples/02-gateways) to a [shop on PostgreSQL](examples/22-shop). They are a Cargo workspace of their own:

```bash
cd examples
pravel start cats-app
```

## For AI assistants

[skills/pravel](skills/pravel/SKILL.md) is an agent skill: one file with what an assistant needs to write an application with pravel. Its Rust blocks run as tests, so it stays true. Claude Code finds it by itself in a checkout of this repository.

`pravel new` puts it into your application, in `.claude/skills/pravel`, with an `AGENTS.md` that has the commands and the rules, and a `CLAUDE.md` that names that file. `pravel add pravel-orm` brings the skill of the extension, in its version. All of them are yours to change: `pravel add` overwrites none, and after an upgrade `pravel update --skills` replaces only those that you did not change. In a project without them, copy the folder:

```bash
git clone --depth 1 https://github.com/praveldev/pravel /tmp/pravel
mkdir -p .claude/skills && cp -R /tmp/pravel/skills/pravel .claude/skills/
```

Every extension has its skill in the same place of its repository. [AGENTS.md](AGENTS.md) is for assistants that work on this repository.

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says how to build and test the repository and what belongs in it, and everyone who takes part follows the [code of conduct](CODE_OF_CONDUCT.md). Report a vulnerability in private, as [SECURITY.md](SECURITY.md) describes, not in an issue.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Pravel by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
