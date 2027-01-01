# Users on a database

CRUD with `pravel-orm` (SeaORM): an `#[entity]` with the settings of its columns (`#[column]`), DTOs with `#[dto]` and their rules, a `Repository`, two migrations and `OrmExceptionFilter`. The database is SQLite in memory, so it is empty at every start; `SQLITE_URL` chooses another SQLite database. The migrations in `src/migrations` run at the start.

NestJS sample: `05-sql-typeorm`.

## Run it

Inside `examples`:

```bash
cargo run -p orm
cargo test -p orm
```

## Change a column

`m20261230_000001_create_users` is written by hand. For the second migration the entity was changed first: `name` got `#[column(name = "full_name", type = "varchar(80)", renamed_from = "name")]`, and `active` was added with `#[column(default = true, index)]`. Then `pravel` compared the entity with the tables and wrote the file:

```bash
export SQLITE_URL='sqlite://users.db?mode=rwc'
pravel migration:run
pravel schema:log
pravel migration:generate describe-columns
```

`renamed_from` keeps the values of the old column, and can go once the migration is there. `schema:log` prints the SQL first, or says that the tables fit the entities. The command reads `examples/orm.rs`, which it writes at its first use.

A generated migration is for the database it was compared with, here SQLite. For PostgreSQL or MySQL, turn on that feature of `pravel-orm`, delete the second migration, and generate it there.

## Try it

```console
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"Ada","email":"ada@example.com"}'
{"id":1,"name":"Ada","email":"ada@example.com","active":true}
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"Ada","email":"ada@example.com"}'
{"message":"Already exists","statusCode":409}
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"","email":"no"}'
{"error":"Bad Request","message":["name should not be empty","email must be an email"],"statusCode":400}
```

The other routes are `GET /users`, `GET /users/:id`, `PATCH /users/:id` and `DELETE /users/:id`.
