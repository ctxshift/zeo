import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';

test('package enables the bundled client and keeps executable overrides user-only', async () => {
  const manifest = JSON.parse(await readFile(new URL('../package.json',import.meta.url),'utf8'));
  assert.equal(manifest.main,'./dist/extension.cjs');
  assert.equal(manifest.extensionKind[0],'workspace');
  assert.equal(manifest.capabilities.untrustedWorkspaces.supported,'limited');
  assert.equal(manifest.contributes.configuration.properties['zeo.server.path'].scope,'machine');
});
