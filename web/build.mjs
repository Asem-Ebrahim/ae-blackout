import * as esbuild from 'esbuild';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const target = process.env.CARGO_TARGET_DIR ?? join(root, 'target');
execFileSync('cargo', ['build', '--release', '--lib', '--target', 'wasm32-unknown-unknown'], { cwd: root, stdio: 'inherit' });

process.chdir(import.meta.dirname);
rmSync('dist', { recursive: true, force: true });
mkdirSync('dist');
cpSync('public', 'dist', { recursive: true });
cpSync(join(target, 'wasm32-unknown-unknown/release/ae_blackout.wasm'), 'dist/engine.wasm');
cpSync('node_modules/@fontsource-variable/archivo/files/archivo-latin-wdth-normal.woff2', 'dist/archivo.woff2');

const options = {
  entryPoints: ['src/main.ts', 'src/worker.ts'],
  bundle: true, minify: true, format: 'esm', target: 'es2022', outdir: 'dist',
  loader: { '.glsl': 'text', '.yml': 'text', '.conf': 'text' }, legalComments: 'eof',
};
if (process.argv.includes('--serve')) {
  const ctx = await esbuild.context(options);
  await ctx.watch();
  const { port } = await ctx.serve({ servedir: 'dist', port: 4830, host: '127.0.0.1' });
  console.log(`http://localhost:${port}`);
} else await esbuild.build(options);
