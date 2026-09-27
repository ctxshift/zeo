import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';

test('package enables the bundled client and keeps executable overrides user-only', async () => {
  const manifest = JSON.parse(await readFile(new URL('../package.json',import.meta.url),'utf8'));
  assert.equal(manifest.main,'./dist/extension.cjs');
  assert.equal(manifest.extensionKind[0],'workspace');
  assert.equal(manifest.capabilities.untrustedWorkspaces.supported,'limited');
  assert.equal(manifest.contributes.configuration.properties['zeo.server.path'].scope,'machine');
  assert.equal(manifest.contributes.configuration.properties['zeo.libclangPath'].scope,'machine');
  assert.equal(manifest.contributes.configurationDefaults['[zeo]']['editor.wordBasedSuggestions'],'off');
  assert.equal(manifest.contributes.semanticTokenScopes[0].language,'zeo');
  assert.ok(manifest.contributes.grammars.some(grammar => grammar.language === 'zeo'));
});
