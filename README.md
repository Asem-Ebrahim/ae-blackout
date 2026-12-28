# AE Blackout

See how your servers fail before you deploy. Give it a Docker Compose file and it simulates one minute of real traffic while a part of the system breaks. Then it names the lines that caused the outage and tests the changes.

**Open the site:** https://asem-ebrahim.github.io/ae-blackout/

![A shop goes dark after its database restarts, and stays lit after the changes](docs/before-after.png)

In the example, the database is gone for 5 seconds. It comes back, and the shop does not: the retries of the waiting requests keep the database connections full. Nothing in the file looks wrong, and 0% of the visitors get an answer.

## On the command line

```
cargo install --git https://github.com/Asem-Ebrahim/ae-blackout
ae-blackout
ae-blackout path/to/project --rps 500
ae-blackout --fix
```

It reads `compose.yml` and the nginx file next to it. `--fix` writes the changes into your files, so commit first. `--json` prints everything for other programs. The exit code is 0 when the system survives every fault, 1 when it does not and 2 when the files cannot be read, so it can stop a deployment.

## What it tries

- Every service crashes
- Every service becomes 20 times slower for 20 seconds
- 2, 5 and 10 times the visitors for 20 seconds

## How it works

| Part | Written in | What it does |
| --- | --- | --- |
| Engine | Rust | Reads the files, simulates every request, suggests changes and tests them. The same code runs in the terminal and, as WebAssembly, in the browser |
| City | GLSL and Three.js | Every window, street light and star is drawn on the graphics card from the result of the simulation |
| Page | TypeScript | Editor, timeline and lists. The engine runs in the background, so the page stays smooth |

A suggestion is never just advice. The change is written into a copy of the file, the file is read again and the same fault is simulated again. The numbers beside a change come from that second run.

[DECISIONS.md](DECISIONS.md) explains why it is built like this.

## What it cannot know

The result is an estimate. A Compose file does not say how fast your code is, so the engine assumes 20 ms and 50 requests at once for an app, 5 ms and 16 at once for a database, and a cache that answers 80% of reads. Write your own numbers where you know them. Docker ignores them:

```yaml
services:
  payments:
    x-blackout:
      latency_ms: 200
      workers: 50
```

Connections are recognized by addresses in the environment, by `depends_on` and by the nginx file. Timeouts, retries and pool sizes are read from variables such as `API_TIMEOUT` and `DB_POOL_SIZE`. What is only in your code stays invisible. Network failures, full disks and Kubernetes files are not covered.

## Privacy

Your files are not sent anywhere. The site has no server and no tracking.

## Build it

You need a current version of Rust with the `wasm32-unknown-unknown` target, and Node.js 22 or newer.

```
cargo test --release
cd web
npm ci
npm start
```

MIT license. Built by Asem Ebrahim.
