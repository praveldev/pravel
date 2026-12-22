# Configurable module

`ConfigModule<O>` reads `<folder>/<NODE_ENV>.env`; the application chooses the folder with the marker `AppConfig`. It is what `ConfigModule.register({ folder })` does in NestJS. For real settings use `pravel-config`, as `06-validation-config` does.

NestJS sample: `25-dynamic-modules`.

## Run it

Inside `examples`:

```bash
cargo run -p dynamic-modules
cargo test -p dynamic-modules
```

## Try it

```console
$ curl -s localhost:3000/
Hello world!
```
