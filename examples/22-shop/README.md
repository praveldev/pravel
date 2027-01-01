# The shop

What it shows: a small but complete pravel application, with accounts, PostgreSQL, a hybrid application and a second service. No single NestJS sample corresponds to it.

Unlike the other examples it needs a PostgreSQL server. The commands below are run inside `examples`. Without a database, `cargo test -p shop` passes and leaves the database tests out.

Customers register, log in, look at products and place orders. Administrators add products. A second program, `fulfilment`, prices shipments and dispatches orders over TCP.

| Program | Serves | Needs |
|---|---|---|
| `shop` | HTTP on port 3000, events on port 3001 | PostgreSQL |
| `fulfilment` | Messages on port 3002 | Nothing |

## Start it

Start a database, which keeps nothing after it stops:

```bash
docker run --rm -d --name shop-db -e POSTGRES_PASSWORD=shop -p 127.0.0.1:5432:5432 postgres:17
```

Start the fulfilment service in one terminal:

```bash
cargo run -p shop --bin fulfilment
```

Start the shop in another. It creates the tables by itself:

```bash
export DATABASE_URL=postgres://postgres:shop@127.0.0.1:5432/postgres
export JWT_SECRET=$(openssl rand -hex 32)
cargo run -p shop
```

Both write one JSON object for each log line, and stop cleanly on Ctrl+C or SIGTERM. When a program cannot start, the reason is the last line, as plain text on stderr.

## A tour

Register two accounts. The third request answers 409, because the email is taken.

```bash
J='content-type: application/json'
curl -i localhost:3000/auth/register -H "$J" -d '{"email":"ann@example.com","password":"test-password-1"}'
curl -i localhost:3000/auth/register -H "$J" -d '{"email":"bob@example.com","password":"test-password-2"}'
curl -i localhost:3000/auth/register -H "$J" -d '{"email":"BOB@example.com","password":"test-password-2"}'
```

No route makes an administrator, because a public one would be a hole. Do it in the database, then log in: a token carries the role from the time of the login.

```bash
docker exec shop-db psql -U postgres -c "UPDATE users SET role = 'admin' WHERE email = 'ann@example.com'"
login() { curl -s localhost:3000/auth/login -H "$J" -d "$1" | sed 's/.*"access_token":"\([^"]*\)".*/\1/'; }
ANN=$(login '{"email":"ann@example.com","password":"test-password-1"}')
BOB=$(login '{"email":"bob@example.com","password":"test-password-2"}')
```

Ann adds a product. Bob may not (403), and a body that breaks two rules gets two messages (400).

```bash
curl -i localhost:3000/products -H "authorization: Bearer $ANN" -H "$J" -d '{"name":"Mug","price_cents":900,"stock":3}'
curl -i localhost:3000/products -H "authorization: Bearer $BOB" -H "$J" -d '{"name":"Cap","price_cents":900,"stock":3}'
curl -i localhost:3000/products -H "authorization: Bearer $ANN" -H "$J" -d '{"name":"","price_cents":-1,"stock":3}'
curl -i 'localhost:3000/products?page=1&limit=20'
```

Bob orders two mugs. The answer says `placed`. The fulfilment service hears of it and reports back, and a moment later the order is `dispatched`.

```bash
curl -i localhost:3000/orders -H "authorization: Bearer $BOB" -H "$J" -d '{"country":"VN","items":[{"product_id":1,"quantity":2}]}'
curl -i localhost:3000/orders/1 -H "authorization: Bearer $BOB"
```

What can go wrong: no token (401), an order of someone else (404), not enough stock (409), and a country without delivery (422).

```bash
curl -i localhost:3000/orders
curl -i localhost:3000/orders/1 -H "authorization: Bearer $ANN"
curl -i localhost:3000/orders -H "authorization: Bearer $BOB" -H "$J" -d '{"country":"VN","items":[{"product_id":1,"quantity":2}]}'
curl -i localhost:3000/orders -H "authorization: Bearer $BOB" -H "$J" -d '{"country":"FR","items":[{"product_id":1,"quantity":1}]}'
```

Stop the fulfilment service and order again: 503, and nothing is stored. Start it, and orders work again without a restart of the shop.

```bash
curl -i localhost:3000/orders -H "authorization: Bearer $BOB" -H "$J" -d '{"country":"VN","items":[{"product_id":1,"quantity":1}]}'
curl -i localhost:3000/health
```

## Settings

They are read from the environment and from a `.env` file in the current folder; a variable of the environment wins.

| Variable | Read by | Default |
|---|---|---|
| `DATABASE_URL` | shop | None: required |
| `JWT_SECRET` | shop | None: required, at least 32 characters |
| `SHOP_HTTP_ADDRESS` | shop | `127.0.0.1:3000` |
| `SHOP_TCP_ADDRESS` | shop (serves), fulfilment (calls) | `127.0.0.1:3001` |
| `FULFILMENT_TCP_ADDRESS` | fulfilment (serves), shop (calls) | `127.0.0.1:3002` |
| `RUST_LOG` | both | `info` |

Addresses are an IP address and a port; host names are not accepted.

The shop also serves its OpenAPI document at `/api-json` and a page for it at `/api`. The page has not been checked in a browser.

## Tests

The tests that need PostgreSQL are ignored by default. Each one creates its own database, so the user in `DATABASE_URL` must be allowed to do that.

```bash
cargo test -p shop
cargo test -p shop -- --include-ignored
```

## Where to look

| Question | File |
|---|---|
| The database in every module (`@Global()`, feature `global`): only the root imports it | [`database_module.rs`](src/database/database_module.rs) |
| Data that is neither a row nor a DTO (`#[interface]`): messages, claims | [`messages.rs`](src/messages.rs), [`jwt_strategy.rs`](src/auth/jwt_strategy.rs) |
| Global guards, interceptors and filters | [`app_module.rs`](src/app_module.rs) |
| Settings from the environment (`@nestjs/config`) | [`config.rs`](src/config/config.rs) |
| DTOs with their rules (`class-validator`), also published in the OpenAPI document (`#[dto]`) | [`credentials_dto.rs`](src/auth/dto/credentials_dto.rs), [`create_order_dto.rs`](src/orders/dto/create_order_dto.rs) |
| Tokens, the global guard, roles and `#[current_user]` (`pravel-auth`) | [`jwt_strategy.rs`](src/auth/jwt_strategy.rs), [`products_controller.rs`](src/products/products_controller.rs) |
| A rate limit on registration and login (`@nestjs/throttler`) | [`auth_module.rs`](src/auth/auth_module.rs) |
| The health check (`@nestjs/terminus`) | [`health_controller.rs`](src/health/health_controller.rs) |
| The OpenAPI document (`@nestjs/swagger`) | [`api.rs`](src/api.rs), [`main.rs`](src/main.rs) |
| The database (`TypeOrmModule.forRootAsync`): pool, migrations at the start, close at shutdown | [`main_db.rs`](src/database/main_db.rs) |
| Entities (`pravel-orm`) | [`product_entity.rs`](src/products/product_entity.rs), [`order_entity.rs`](src/orders/order_entity.rs), [`account_entity.rs`](src/users/account_entity.rs) |
| `Repository`: insert, pages, filters, an update that happens once | [`users_service.rs`](src/users/users_service.rs), [`orders_service.rs`](src/orders/orders_service.rs) |
| A repository of your own (`#[repository]`): taking stock without overselling | [`product_stock.rs`](src/products/product_stock.rs) |
| A transaction (`with_transaction`), and an event after it | [`orders_service.rs`](src/orders/orders_service.rs) |
| Answers for errors of the database | [`db_error_filter.rs`](src/common/db_error_filter.rs) |
| Calling another service with a time limit | [`shipping_client.rs`](src/shipping/shipping_client.rs) |
| An interface as a provider, replaced in a test | [`product_repository.rs`](src/products/product_repository.rs), [`products.rs`](tests/products.rs) |

`Repository<Product, MainDb>` itself implements `ProductRepository`, so there is no class between them.

The tables are made by the SQL file in [`migrations`](migrations/0001_init.sql), which `sqlx::migrate!` runs at the start: several nodes may start at once. The entities describe the columns that the shop uses; they do not create anything. `#[exclude]` keeps a column out of every answer, such as the password hash of [`account_entity.rs`](src/users/account_entity.rs).

`OrmExceptionFilter` of `pravel-orm` answers errors of the database for most applications. The shop keeps a filter of its own, because it words the 503 and treats other errors differently.

The methods of `ProductRepository` return a `BoxFuture`. A Rust trait with `async fn` cannot be used as `dyn Trait`, so the future is put in a box by hand. Only traits behind `dyn` need this.

## Before you copy it

- **The TCP ports have no authentication and no encryption.** Whoever reaches port 3001 can mark orders as dispatched. Keep both ports on one machine or in a private network.
- **Registration reveals which emails have an account.** It answers 409 for a taken email, although login hides it. Hiding it there too needs a confirmation by email, which the shop does not have.
- **The rate limit of `/auth` counts in memory, by the address of the connection.** Each of several nodes counts on its own, and behind a proxy every client has the address of the proxy until you name it in `trusted_proxies`.
- **Events are delivered at most once.** When one side is restarting, an event is lost and its order stays `placed`. An order that is finished while the shop shuts down always ends like this, because the shop no longer accepts the answer. A real shop needs an outbox table or a broker, and a job that repeats what is missing.
- **A 408 does not always mean that nothing happened.** The time limit rolls back an open transaction, but it can also end a request just after the order was stored.
- **`pravel-orm` is built without TLS.** For a database on another machine, turn on its feature `tls` and put `?sslmode=verify-full` in `DATABASE_URL`.
- A token stays valid for 15 minutes, even when the account changes in the meantime. There is no logout and no password reset.
