# Gateway

A WebSocket gateway at `/ws` with the two messages of the NestJS sample, `events` and `identity`, and a page at `/` that sends them. Frames are JSON, `{ "event": .., "data": .. }`; socket.io is not supported.

NestJS sample: `16-gateways-ws` (same protocol); `02-gateways` has the same messages over socket.io.

## Run it

Inside `examples`:

```bash
cargo run -p gateways
cargo test -p gateways
```

## Try it

Open http://localhost:3000 and press the buttons, or use the WebSocket client of Node 22:

```console
$ node -e 'const s=new WebSocket("ws://localhost:3000/ws");s.onopen=()=>{s.send(JSON.stringify({event:"events",data:null}));s.send(JSON.stringify({event:"identity",data:42}))};s.onmessage=m=>console.log(m.data);setTimeout(()=>process.exit(0),1000)'
{"event":"events","data":1}
{"event":"events","data":2}
{"event":"events","data":3}
42
```
