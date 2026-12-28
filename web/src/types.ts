export type Role = 'proxy' | 'app' | 'database' | 'cache' | 'queue';
export type Verdict = 'holds' | 'recovers' | 'stays down';

export interface Edge { to: number; timeout: number | null; tries: number; pool: number | null }
export interface Service {
  name: string; role: Role; image: string; file: string; line: number; copies: number; workers: number;
  latency: number; restart: boolean; connections: number | null; edges: Edge[];
}
export interface System { services: Service[]; entry: number[]; notes: string[] }
export interface Change { line: number; before: string | null; after: string }
export interface Finding {
  level: 'risk' | 'warning' | 'note'; title: string; why: string; file: string; line: number; text: string; edits: Change[];
}
export interface Scenario { kind: 'crash' | 'slow' | 'traffic' | 'nothing'; n: number; what: string }
export interface Reading { system: System; findings: Finding[]; scenarios: Scenario[] }
export interface Summary { what: string; verdict: Verdict; success: number; requests: number; wasted: number }
/** Busy share, waiting, failed, and whether it is up. */
export type ServiceStep = [number, number, number, number];
export interface Timeline {
  summary: Summary; ok: number[]; failed: number[]; p95: number[]; services: ServiceStep[][]; edges: [number, number][][];
}
export interface Proof { finding: number | null; before: number; after: number; verdict: Verdict }
export interface SourceFile { name: string; text: string }

export const STEP_S = 0.25;
export const LENGTH_S = 60;
export const FAULT_AT = 15;
