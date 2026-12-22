# Chat on two nodes

A WebSocket chat with rooms that runs as two nodes: a message said on one reaches the clients of the other, and a client that reconnects gets what it missed. The nodes share a broker in memory, or Redis when `REDIS_URL` is set (not tried with this example). [`client.js`](client.js) is a browser client that reconnects.

NestJS sample: none in `sample`.

## Run it

Inside `examples`:

```bash
cargo run -p ws-cluster             # ports 3000 and 3001
cargo run -p ws-cluster -- 4000      # one node
cargo test -p ws-cluster
```

## Try it

Save this as `chat.js` and run `node chat.js` (Node 22):

```js
const open = (port, name) => new Promise((done) => {
  const socket = new WebSocket(`ws://127.0.0.1:${port}/ws?name=${name}`);
  socket.onmessage = ({ data }) => console.log(`${name} <`, data.replace(/"token":"[^"]*"/, '"token":"..."'));
  socket.onopen = () => { socket.send(JSON.stringify({ event: 'pravel:recover', data: { token: null, offset: null } })); done(socket); };
});
(async () => {
  await open(3000, 'ann');
  const bob = await open(3001, 'bob');
  setTimeout(() => bob.send(JSON.stringify({ event: 'say', data: { room: 'lobby', text: 'hi' } })), 300);
  setTimeout(() => process.exit(0), 1200);
})();
```

```console
ann < {"event":"pravel:session","data":{"id":"ea7fb827362d02ee0000000000000000","offset":"0-0","recovered":false,"token":"..."}}
bob < {"event":"pravel:session","data":{"id":"0788f6855accf1600000000000000000","offset":"0-0","recovered":false,"token":"..."}}
ann < {"event":"said","data":{"room":"lobby","text":"hi","from":"bob"},"offset":"1-0"}
```

A plain request is not a WebSocket:

```console
$ curl -s localhost:3000/ws
Connection header did not include 'upgrade'
```

The server trusts the `name` of the query string. A real application checks a token there.
