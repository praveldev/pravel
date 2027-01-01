# Changelog

Pravel follows [Semantic Versioning](https://semver.org). Before 1.0, a new minor version may break code, and its entry says what to write instead. Every crate of this repository has the same version.

## 0.3.0

Look at these two first. They compile without an error and behave differently.

- **An entity of `pravel-orm` can now be returned by a handler as it is.** `#[entity]` writes `Serialize`, so `Ok(user)` with a `password_hash: String` answers with the hash, where 0.2.0 did not compile. Look at every `#[entity]` that has no `Serialize` today: put `#[exclude]` on the struct to keep it as it is, or on each field that no answer may show.
- **A method named like a lifecycle hook now runs.** In a block of `#[injectable]`, `#[controller]`, `#[gateway]` or `#[commands]`, `on_module_init`, `on_application_bootstrap`, `on_module_destroy`, `before_application_shutdown` and `on_application_shutdown` are hooks. In 0.2.0 they were ordinary methods. Search your blocks for the five names: remove calls by hand, which would run the method twice, and rename a method that is no hook.
- Such a method that cannot be a hook is now a compile error, which says the repair:
  - `pub`, as in `pub async fn on_module_init(&self)`, which a call by hand from elsewhere needed: remove `pub` and the call.
  - No `async`, no `Result` to return, parameters other than the signal of a shutdown hook, `&mut self` or `self: Arc<Self>`, or generics: change the signature or rename the method.
  - A route, `#[cron]` or another attribute that calls it: rename the method.
  - A class with `scope = REQUEST`, which has no hooks: move the method to another class, or rename it.

Other breaking changes, and what to write instead:

- `repository.find()` and `User::find()` take a condition. Every row is `find_all()`; `User::find().filter(c)` is `User::find(c)`. In a method `find_all` of your own `#[repository]` class, the hidden one is `(**self).find_all()`. A function `find_all` in your own `impl User` needs another name (E0592). `find_one(condition)` and `find_one_or_fail(condition)` are new, and `find_by`, `find_one_by` and `find_one_by_or_fail` go on working.
- A trait of your own on `Repository<..>` with a method `find_one`, `find_all` or `find_one_or_fail` now loses to the one of `Repository`, without an error: rename yours.
- `#[derive(Serialize)]` above `#[entity]` is E0119: remove the derive. An `impl Serialize` of your own for a row is E0119: put `#[exclude]` on the struct. Below `#[entity]` a derive still compiles, except beside `#[exclude]` on the struct: remove it there.
- A field of an entity whose type cannot be written as JSON is E0277: `#[exclude]` for a secret, `#[interface]` on the type otherwise. With the feature `openapi` of `pravel-orm`, the type also needs a schema.
- A method and an `impl OnModuleInit for X` for one hook are E0119: keep the method.
- In `#[dto]`, a `#[default]`, `#[exclude]`, `#[expose]` or `#[flatten]` on a field belongs to `#[dto]` now. A derive of your own that reads it goes on another type.
- `#[dto]` of `pravel-validation` and `#[entity]` of `pravel-orm` need `pravel` itself in the manifest of the application, also in a package of a workspace that only holds these types.
- The prelude of `pravel` has the new names `json!`, `interface` and `global`. A file with a second glob import that brings another `json!` gets E0659: import the one you mean by name, such as `use serde_json::json;`.
- `pravel generate resource` of the 0.3.0 CLI refuses an application that is still on 0.2.0. Raise the version of every crate of pravel in `Cargo.toml`, all to the same one, then run `cargo fetch` and `pravel update --skills`.

New, and nothing to change for it:

- An application needs neither serde, serde_json nor schemars: `#[interface]` for plain data, with `#[exclude]`, `#[expose(name = "..")]`, `#[default]`, `#[flatten]`, `camel_case`, `snake_case`, `lowercase` and `forbid_non_whitelisted`, also in `#[dto]`; `json!` and `Value` in the prelude; `pravel::serde` and `pravel::serde_json`. To use them: `#[interface]` for `#[derive(Serialize, Deserialize)]`, then `pravel remove serde serde_json`.
- Lifecycle hooks as methods of the class, and `#[module] impl AppModule { .. }` for those of a module.
- `#[global]`, with the feature `global` of `pravel`, for what nearly every module needs. A library crate does not see the globals of an application.
- `pravel-orm`: `#[column(..)]` for the settings of a column, `order::UserId` for `order::Column::UserId`.
- `pravel lint` warns about a method with a hook's name in a block without an attribute, and about a `#[global]` module that no `imports` lists. `pravel info` marks global modules.

Also fixed:

`pravel-cli`: `pravel add` with several packages and features failed in a project whose `pravel` has a version, as in the command that `pravel generate resource` prints, with `feature `sqlite` activated for crate `pravel-orm` but the crate wasn't specified`. The same happened when you wrote a version yourself, as in `pravel add serde@1 uuid -F serde/derive`. In 0.2.0, add the packages that have features one by one.

`pravel-cli`: the `pravel migration:run` that is printed as a next step now has the `--database` and `-p` that it needs, so that it works in an application with several databases.

## 0.2.0

A handler that takes a whole JSON body as a type, `#[body] dto: Dto`, is faster: the bytes are decoded straight into `Dto`, unless a pipe of the route or of the argument needs the parsed value first. Maps, flattened types, internally tagged and untagged enums, adjacently tagged enums whose keys do not arrive in alphabetical order, and enum variants with named or several fields gain nothing. A struct visitor written by hand now sees the fields in the order of the body. Responses do not change. A `Deserialize` written by hand may now run twice for one request.

A request costs fewer allocations, most of all on a route with several `query(..)` arguments: they now parse the query once. In our measurement a route with three of them went from 44 allocations to 27, and took about a third less time in process. **One behaviour changes:** a Tower layer added with `map_router`, or on the route given to `add_route`, is now applied when the application starts and no longer again for every request. A layer that keeps its state in the service it makes, such as `ConcurrencyLimitLayer`, therefore starts to work across requests, so an application that has one can begin to queue or refuse requests. With `map_router`, each method of a path has a state of its own, and the path with a trailing slash has another. `GlobalConcurrencyLimitLayer` already worked across requests.

**Breaking: an application must be started by `#[pravel::main]`.** With `#[tokio::main]` or a runtime you build, `Factory::create`, `create_with_adapter`, `create_application_context` and `create_microservice` now fail with `AppError::NotStartedByMain` before any provider is created.

- Write `#[pravel::main]` on `async fn main()` in place of `#[tokio::main]`.
- Without macros, call `pravel::run(future)` (`pravel_core::run`) from a plain `fn main()`.
- For the number of worker threads, set the environment variable `TOKIO_WORKER_THREADS` in place of `worker_threads = ..`.
- In tests, add `pravel-testing` to the dev-dependencies; `#[tokio::test]` then works as before.

Two limits of the server, both off unless set.

- `App::set_max_connections` and `ServeOptions::max_connections` limit how many HTTP connections are open at once, as `server.maxConnections` does in Node. Further clients wait in the queue of the operating system; Node closes them. An upgraded connection, such as a WebSocket, no longer counts.
- The metadata key `BODY_LIMIT` gives one route or controller its own maximum body size, higher or lower than `App::set_body_limit`: `#[set_metadata(BODY_LIMIT, 6 * 1024 * 1024)]`. `HttpRequest::set_body_limit` changes it for one request, for middleware and guards.

`pravel-cli` has commands for the database of `pravel-orm`, as `typeorm` has. `pravel migration:create <name>` writes an empty migration and lists it in your `Migrator`, or writes the `Migrator` and names it in the options of the database. `pravel migration:run`, `migration:revert` and `migration:show`, and `pravel query <sql>`, which runs one statement that only reads and works on SQLite only so far, run `examples/orm.rs` of your application, a tool on `pravel_orm::cli` which is written when it is missing and never changed afterwards. They take `--database <marker>`, `-p`, `--json` and, to build the tool, `--release` and `-F`. They need a library (`src/lib.rs`) and `pravel-orm` with `migrations`, in the version that has `pravel_orm::cli`.

On SQLite and PostgreSQL, `pravel migration:generate <name>` writes the migration for what your entities have and the tables lack: it only adds, names what it left out, and `--check` only compares. `pravel schema:log` prints what it would do, `pravel schema:sync` changes the tables without a migration and `pravel schema:drop --confirm <database>` deletes all tables of a database on this machine. `pravel generate resource` now lists its entity in `.entities(..)` of the options.

`pravel-cli` generates more of an application.

- `pravel generate provider <name> <feature>` (`g pr`) writes an injectable with a name of its own, such as a repository, and lists it in the module of the feature.
- `pravel generate guard <name> <feature>` (`g gu`) writes a guard into `<feature>/guards/`. It lets everybody in until it is written and does nothing until `#[use_guards]` names it.
- `pravel generate resource <name>` (`g res`) writes a module, a controller and a service with one route, without CRUD.
- These three refuse, and change nothing, when they cannot do the whole job: for example a provider named like its feature, a `mod` line that would keep the new file from being compiled, or a resource whose folder exists.
- `pravel generate resource <name> <field:type>.. [--database <marker>]`, as in `pravel generate resource products name:string:unique price:i64`, writes a working CRUD on a table: the entity, a migration that is listed in your `Migrator`, the DTOs, the service, the controller, the module and a test on SQLite in memory. The types are `string`, `text`, `i32`, `i64`, `f64`, `bool`, `date`, `datetime`, `uuid`, `decimal` and `json`, with `:unique` and `:optional`. It needs a library (`src/lib.rs`), `pravel-orm` with `migrations` and `pravel-validation`; when a package is missing, it changes nothing and prints the commands that add it. In a project without a database it writes `src/database/mod.rs`, which uses the file `app.db` in development builds. On SQLite, a `decimal` is stored as a floating-point number and keeps about 15 digits.
- `pravel generate` now refuses, for `module`, `controller` and `service` too, when the list of the `#[module]` has another entry with the name of the new class, such as `crate::shared::CatsService` or a generic one. Before, it added only the `use` and reported success. Choose another name, or remove that entry.

`pravel-cli` prepares an application for AI assistants.

- `pravel new` also writes `AGENTS.md`, a `CLAUDE.md` that names it, and the skill of pravel in `.claude/skills/pravel/SKILL.md`.
- `pravel add` copies the skill of an extension of pravel, in the version that the application uses, to `.claude/skills/<package>/SKILL.md`. It overwrites none, and does nothing in an application without the skill of pravel.

- `pravel update --skills [name..]` replaces the skills by those of the versions that the application uses, after an upgrade. A skill that you changed is kept; `--force` with its name keeps your text as `SKILL.md.old`. `pravel new` and `pravel add` record what they write in `.claude/skills/.pravel.json`, which you commit with the skills, and `pravel info` and `pravel add` say when a skill is older than its crate. In a project made before that file, run the command once: a skill that differs from the new text is kept, since pravel cannot know whether you changed it. With such a record, and when it adds an extension, `pravel add` now waits for Cargo as a child process on Unix; before, Cargo took its place.

- `pravel check` runs the format check, `pravel lint` and the tests of the workspace in one run and changes nothing. `--json` prints the result on one line: each problem with its file, line, message and suggested change.

- `pravel info` tells what an application is made of: modules with their lists, classes with their dependencies and enhancers, and routes with their whole path. It reads the sources and builds nothing. `--json` prints it on one line.

`pravel-cli` works on Windows.

- `pravel start --watch` restarts the application after a change. Before, the build could not replace the running program and failed with `Access is denied`. It now runs `cargo check` while the application still runs, stops it, and then builds.
- `pravel new --pravel <dir>` and `pravel add app --path <dir>` write `C:\..` and not `\\?\C:\..` into `Cargo.toml`.

`pravel-cli` knows applications in a desktop window, with the extension `pravel-app`.

- `pravel add app` adds `pravel-app` and writes the files of a Tauri window. It overwrites no file of yours.
- `pravel build desktop` makes installers with `cargo tauri build`, which needs `cargo install tauri-cli --version "^2" --locked`.
- `pravel start` runs `cargo tauri dev` when `tauri.conf.json` sets `build.devUrl`, and `--watch` also watches the page and the configuration of the window.
- `pravel lint` finds a `#[commands]` block whose class nothing names, as it does for controllers.
- `pravel lint` warns about feature folders of one crate whose sources use each other in a loop, which `#[module]` cannot see. A warning does not change the exit code. List a loop that is meant in `Cargo.toml`: `allowed-loops = [["jobs", "profiles"]]` in `[package.metadata.pravel]`.

## 0.1.0

The first version.

- **Modules and dependency injection**, checked by the compiler: `#[module]`, `#[injectable]`, `use_class`, `use_value`, `use_factory`, `use_existing`, configurable modules and request scope. A missing provider, a cycle, or a provider that is not exported does not compile.
- **The request pipeline of NestJS** on Axum: middleware, guards, interceptors, pipes and exception filters, for the application, a controller or a route.
- **HTTP**: routes, typed parameters, custom decorators, versioning, server-sent events, files, HTTPS with the feature `tls`.
- **Microservices** with the feature `microservices`: message and event patterns, `ClientProxy`, hybrid applications and a TCP transport that talks to NestJS.
- **Lifecycle hooks** and graceful shutdown.
- **`pravel-testing`**: test modules, overrides of providers and guards, requests without a port.
- **`pravel-cli`**: `new`, `generate`, `start --watch`, `build`, `test`, `lint`, `format`, `add` and `remove`.
- **No macros needed**: every macro has a hand-written form on the same public API.
- An agent skill in `skills/pravel` and numbered applications in `examples`.

Sixteen extension crates, each in a repository of its own, are listed in the [README](README.md#extension-crates).
