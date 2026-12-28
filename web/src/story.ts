import type { Scenario, Summary, System } from './types';

/** Who is affected. A single service is called by its name. */
const name = (system: System, s: Scenario) => system.services[s.n]?.name ?? '';

/** One sentence for the moment that is on screen. */
export function headline(system: System, s: Scenario, r: Summary, time: number, served: number): string {
  if (s.kind === 'nothing') {
    return r.verdict === 'holds' ? 'A normal day. Every visitor gets an answer.' : 'This setup fails on a normal day.';
  }
  const who = name(system, s);
  const restarts = system.services[s.n]?.restart;
  const end = s.kind === 'crash' ? (restarts ? 20 : 60) : 35;
  if (time < 15) return 'All is well.';
  if (time < end && time < 42) {
    if (s.kind === 'crash') return `${who} just crashed.`;
    return s.kind === 'slow' ? `${who} is 20 times slower.` : `${s.n} times the visitors are here.`;
  }
  if (time < 42) {
    if (served > 0.95) return s.kind === 'traffic' ? 'The rush is over.' : `${who} is back, and so are the visitors.`;
    return s.kind === 'traffic' ? 'The rush is over. The errors are not.' : `${who} is back. The visitors are not.`;
  }
  return verdict(system, s, r);
}

/** What happened, after it is over. */
export function verdict(system: System, s: Scenario, r: Summary): string {
  const who = name(system, s);
  if (s.kind === 'nothing') return headline(system, s, r, 60, 1);
  if (r.verdict === 'stays down') {
    if (s.kind === 'crash') {
      return system.services[s.n].restart ? `${who} was gone for 5 seconds. The site never came back.` : `${who} crashed, and nothing started it again.`;
    }
    return s.kind === 'slow' ? `${who} was slow for 20 seconds. The site never came back.` : 'The rush lasted 20 seconds. The site never came back.';
  }
  if (r.verdict === 'recovers') {
    if (s.kind === 'crash') return `${who} was gone for 5 seconds, and everything recovered.`;
    return s.kind === 'slow' ? `${who} was slow for 20 seconds, and everything recovered.` : 'The rush hurt, and everything recovered.';
  }
  if (s.kind === 'crash') return `${who} crashed, and visitors hardly noticed.`;
  return s.kind === 'slow' ? `${who} was slow, and visitors hardly noticed.` : `${s.n} times the visitors, and nothing broke.`;
}

export const percent = (n: number) => `${n >= 10 ? Math.floor(n) : Math.floor(n * 10) / 10}%`;
