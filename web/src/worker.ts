/// Runs the Rust engine away from the page, so that the city never stutters.
interface Engine {
  memory: WebAssembly.Memory;
  alloc(len: number): number;
  free(ptr: number, len: number): void;
  ask(ptr: number, len: number): bigint;
}

const engine: Promise<Engine> = fetch(new URL('engine.wasm', self.location.href))
  .then((r) => {
    if (!r.ok) throw new Error(`The engine could not be loaded (${r.status}).`);
    return r.arrayBuffer();
  })
  .then((bytes) => WebAssembly.instantiate(bytes))
  .then((m) => m.instance.exports as unknown as Engine);

self.onmessage = async (e: MessageEvent<{ id: number; parts: string[] }>) => {
  const { id, parts } = e.data;
  try {
    const x = await engine;
    const input = new TextEncoder().encode(parts.map((p) => p.replaceAll('\0', '')).join('\0'));
    const at = x.alloc(input.length);
    new Uint8Array(x.memory.buffer, at, input.length).set(input);
    const packed = BigInt.asUintN(64, x.ask(at, input.length));
    const ptr = Number(packed >> 32n), len = Number(packed & 0xffffffffn);
    const text = new TextDecoder().decode(new Uint8Array(x.memory.buffer, ptr, len));
    x.free(ptr, len);
    self.postMessage({ id, answer: JSON.parse(text) });
  } catch (error) {
    self.postMessage({ id, answer: { error: error instanceof Error ? error.message : String(error) } });
  }
};
