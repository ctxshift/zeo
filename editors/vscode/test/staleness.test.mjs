import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { newerCompilerInput } from '../src/staleness.mts';

test('reports newer sources and binaries only in a compiler checkout', async () => {
  const root = await mkdtemp(path.join(tmpdir(), 'zeo-editor-'));
  try {
    const binary = process.platform === 'win32' ? 'zeo-lsp.exe' : 'zeo-lsp';
    const active = path.join(root, 'extension', binary);
    const checkout = path.join(root, 'checkout');
    const parser = 'src/frontend/syntax/parser.rs';
    const server = 'src/bin/zeo-lsp.rs';
    const asset = 'assets/std-text.zeo';
    const workspaceBinary = path.join('target', 'debug', binary);
    async function create(file, timestamp) {
      await mkdir(path.dirname(file), { recursive: true });
      await writeFile(file, '');
      await utimes(file, timestamp, timestamp);
    }
    await create(active, 200);
    await create(path.join(checkout, workspaceBinary), 300);
    await create(path.join(checkout, parser), 100);
    assert.equal(await newerCompilerInput(checkout, active), undefined);
    await create(path.join(checkout, server), 100);
    assert.equal(await newerCompilerInput(checkout, active), workspaceBinary);
    await create(path.join(checkout, workspaceBinary), 200);
    assert.equal(await newerCompilerInput(checkout, active), undefined);
    await create(path.join(checkout, server), 300);
    assert.equal(await newerCompilerInput(checkout, active), server);
    await create(path.join(checkout, server), 100);
    await create(path.join(checkout, asset), 300);
    assert.equal(await newerCompilerInput(checkout, active), asset);
    const ffiAsset = 'assets/std-ffi.zeo';
    await create(path.join(checkout, asset), 200);
    await create(path.join(checkout, ffiAsset), 300);
    assert.equal(await newerCompilerInput(checkout, active), ffiAsset);
  } finally {
    await rm(root, { recursive: true });
  }
});
