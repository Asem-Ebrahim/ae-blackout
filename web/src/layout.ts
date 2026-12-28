import type { System } from './types';

export interface Spot { x: number; z: number }

/** Services in the order in which a request reaches them, from left to right. */
export function arrange(system: System): { spots: Spot[]; width: number; depth: number } {
  const n = system.services.length;
  const layer = new Array<number>(n).fill(0);
  // The longest way to each service. The limit also ends circular connections.
  for (let round = 0; round < Math.min(n, 8); round++) {
    system.services.forEach((s, i) => s.edges.forEach((e) => {
      if (e.to !== i && !system.entry.includes(e.to)) layer[e.to] = Math.min(6, Math.max(layer[e.to], layer[i] + 1));
    }));
  }
  const used = [...new Set(layer)].sort((a, b) => a - b);
  const rows = used.map((l) => layer.flatMap((x, i) => (x === l ? [i] : [])));
  const spots: Spot[] = new Array(n);
  const wide = 11.5;
  let depth = 0;
  rows.forEach((row, c) => {
    const size = row.map((i) => Math.min(4, system.services[i].copies) * 4 + 5);
    const total = size.reduce((a, b) => a + b, 0);
    let z = -total / 2;
    row.forEach((i, k) => {
      // Every other column is moved a little, so that names do not cover each other.
      spots[i] = { x: (c - (rows.length - 1) / 2) * wide, z: z + size[k] / 2 + (row.length === 1 ? (c % 2 ? 2.5 : -2.5) : 0) };
      z += size[k];
    });
    depth = Math.max(depth, total);
  });
  return { spots, width: (rows.length - 1) * wide + 8, depth };
}
