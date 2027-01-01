# Queues

`pravel-queue`: a route adds a job and answers at once; a processor does it later, with three attempts. The body is a `#[dto]` of `pravel-validation`, so an empty file name adds no job; the job itself is an `#[interface]`, as it goes to the store. Jobs are kept in memory and are lost when the program ends. Set `REDIS_URL` to keep them in Redis (not tried with this example).

NestJS sample: `26-queues`.

## Run it

Inside `examples`:

```bash
cargo run -p queues
cargo test -p queues
```

## Try it

```console
$ curl -si localhost:3000/audio/transcode -H 'content-type: application/json' -d '{"file":"song.mp3"}' | head -n 1
HTTP/1.1 202 Accepted
$ curl -s localhost:3000/audio/done
["song.mp3"]
```
