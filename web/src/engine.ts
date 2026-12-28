import type { SourceFile } from './types';

/** One background thread that answers questions in order. */
export class Engine {
  private worker!: Worker;
  private next = 0;
  private open = new Map<number, (answer: unknown) => void>();

  constructor() {
    this.start();
  }

  /** Drops everything that is still being worked on. Nobody waits for old questions. */
  reset(): void {
    if (!this.open.size) return;
    this.worker.terminate();
    this.open.clear();
    this.start();
  }

  private start(): void {
    this.worker = new Worker('worker.js', { type: 'module' });
    this.worker.onmessage = (e: MessageEvent<{ id: number; answer: unknown }>) => {
      this.open.get(e.data.id)?.(e.data.answer);
      this.open.delete(e.data.id);
    };
    this.worker.onerror = () => {
      for (const done of this.open.values()) done({ error: 'The engine stopped. Reload the page to start it again.' });
      this.open.clear();
    };
  }

  async ask<T>(question: string, rps: number, detail: string | number, files: SourceFile[]): Promise<T> {
    const id = this.next++;
    const parts = [question, String(rps), String(detail), ...files.flatMap((f) => [f.name, f.text])];
    const answer = await new Promise<unknown>((done) => {
      this.open.set(id, done);
      this.worker.postMessage({ id, parts });
    });
    const error = (answer as { error?: string }).error;
    if (error) throw new Error(error);
    return answer as T;
  }
}
