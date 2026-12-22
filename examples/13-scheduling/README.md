# Scheduling

`pravel-schedule`: a cron job every second, an interval of 500 ms and a timeout of 200 ms. Jobs run only in an application that listens.

NestJS sample: `27-scheduling`.

## Run it

Inside `examples`:

```bash
cargo run -p scheduling
cargo test -p scheduling
```

## Try it

Two seconds after the start (the counts depend on when you ask):

```console
$ curl -s localhost:3000/tasks
{"cron":2,"interval":4,"timeout":1}
```
