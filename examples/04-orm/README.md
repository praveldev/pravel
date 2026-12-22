# Users on a database

CRUD with `pravel-orm` (SeaORM): an entity, a repository and `OrmExceptionFilter`. The database is SQLite in memory, so it is empty at every start; `SQLITE_URL` chooses another SQLite database. For PostgreSQL or MySQL, also turn on that feature of `pravel-orm`. The `CREATE TABLE` statement is written for SQLite.

NestJS sample: `05-sql-typeorm`.

## Run it

Inside `examples`:

```bash
cargo run -p orm
cargo test -p orm
```

## Try it

```console
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"Ada","email":"ada@example.com"}'
{"id":1,"name":"Ada","email":"ada@example.com"}
$ curl -s localhost:3000/users -H 'content-type: application/json' -d '{"name":"Ada","email":"ada@example.com"}'
{"message":"Already exists","statusCode":409}
```

The other routes are `GET /users`, `GET /users/:id`, `PATCH /users/:id` and `DELETE /users/:id`.
