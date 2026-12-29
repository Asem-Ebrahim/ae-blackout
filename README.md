# AE Blackout

I wanted to see how a server setup falls over before it's live. You give this a Docker Compose file, it simulates one minute of traffic and breaks something halfway through. Then it tells you which lines caused the outage, and it tries out the fix.

**Open the site:** https://asem-ebrahim.github.io/ae-blackout/

![A shop goes dark after its database restarts, and stays lit after the changes](docs/before-after.png)

In the example the database disappears for 5 seconds. The database comes back but the shop doesn't, because all the waiting requests keep retrying and fill up the connections. You can stare at the file and nothing looks wrong, and still 0% of the visitors get an answer.

## On the command line

```
cargo install --git https://github.com/Asem-Ebrahim/ae-blackout
ae-blackout
ae-blackout path/to/project --rps 500
ae-blackout --fix
```

It reads `compose.yml` and the nginx file next to it. `--fix` edits your files, so commit first. `--json` prints everything for other programs. Exit code 0 means the system survived every fault, 1 means it didn't, and 2 means the files couldn't be read, so you can use it to block a deploy.

## What it breaks

- Every service crashes
- Every service becomes 20 times slower for 20 seconds
- 2, 5 and 10 times the visitors for 20 seconds

## How it works

| Part | Written in | What it does |
| --- | --- | --- |
| Engine | Rust | Reads the files, simulates every request, suggests changes and tests them. The same code runs in the terminal and, as WebAssembly, in the browser |
| City | GLSL and Three.js | Every window, street light and star is drawn on the graphics card from the result of the simulation |
| Page | TypeScript | Editor, timeline and lists. The engine runs in the background, so the page stays smooth |

I didn't want it to hand out advice it hadn't tried. So every change goes into a copy of your file, the file gets read again, and the same fault runs again. The numbers next to a change come from that second run.

[DECISIONS.md](DECISIONS.md) has the reasons behind how I built it.

## What it can't know

It's an estimate. A Compose file doesn't say how fast your code is, so I had to assume 20 ms and 50 requests at once for an app, 5 ms and 16 at once for a database, and a cache that answers 80% of reads. If you know your real numbers, put them in. Docker ignores them:

```yaml
services:
  payments:
    x-blackout:
      latency_ms: 200
      workers: 50
```

It works out who talks to who from the addresses in the environment, `depends_on` and the nginx file. Timeouts, retries and pool sizes come from variables like `API_TIMEOUT` and `DB_POOL_SIZE`. If something is only in your code, it can't see it. It also doesn't do network failures, full disks or Kubernetes files.

## Privacy

Your files don't go anywhere. The site has no server and no tracking.

## Build it

You'll need a current version of Rust with the `wasm32-unknown-unknown` target, and Node.js 22 or newer.

```
cargo test --release
cd web
npm ci
npm start
```

MIT license. Built by Asem Ebrahim.
