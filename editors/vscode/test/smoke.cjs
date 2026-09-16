const assert = require('node:assert/strict');
const vscode = require('vscode');

async function eventually(predicate, message) {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    if (await predicate()) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error(message);
}

exports.run = async function () {
  const extension = vscode.extensions.getExtension('ctxshift.zeo');
  assert.ok(extension, 'packaged extension installed');
  await extension.activate();
  if (process.env.ZEO_SMOKE_UNTRUSTED === '1') {
    assert.equal(vscode.workspace.isTrusted,false);
    assert.ok(extension.exports.status().every(s => s.state === 'untrusted' && !s.pid));
    console.log('Untrusted workspace kept native analysis disabled.');
    return;
  }
  if (process.env.ZEO_SMOKE_NESTED) {
    const path = require('node:path');
    const fs = require('node:fs/promises');
    const root = process.env.ZEO_SMOKE_NESTED;
    const document = await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(root,'nested','main.zeo')));
    await vscode.window.showTextDocument(document);
    await eventually(() => vscode.languages.getDiagnostics(document.uri).length > 0,'nested workspace file is analyzed');
    await fs.writeFile(path.join(root,'nested','choice.txt'),'42');
    await eventually(() => vscode.languages.getDiagnostics(document.uri).length === 0,'actual nested input is watched');
    console.log('Nested project input watches, glob characters in paths and ignored workspace executable override passed.');
    return;
  }
  const document = await vscode.workspace.openTextDocument({language:'zeo', content:'// 🦀\r\nfn main() -> i32 { return true; }'});
  await vscode.window.showTextDocument(document);
  await eventually(() => vscode.languages.getDiagnostics(document.uri).some(d => d.source === 'zeo'), 'live unsaved diagnostic');
  const diagnostic = vscode.languages.getDiagnostics(document.uri)[0];
  assert.equal(diagnostic.range.start.line, 1);
  const edit = new vscode.WorkspaceEdit();
  edit.replace(document.uri, new vscode.Range(0,0,document.lineCount,0), 'fn main() -> i32 { return 42; }');
  assert.ok(await vscode.workspace.applyEdit(edit));
  await eventually(() => vscode.languages.getDiagnostics(document.uri).length === 0, 'diagnostic clears after correction');
  for (let crash = 0; crash < 3; crash++) {
    const status = extension.exports.status().find(s => s.state === 'running');
    assert.ok(status?.pid,'server process available');
    process.kill(status.pid);
    if (crash < 2) await eventually(() => extension.exports.status().some(s => s.state === 'running' && s.pid !== status.pid),'crashed server restarts');
    else await eventually(() => extension.exports.status().some(s => s.state === 'failed'),'repeated crashes stop at restart limit');
  }
  await vscode.commands.executeCommand('zeo.restartServer');
  await eventually(() => extension.exports.status().some(s => s.state === 'running'),'manual restart recovers');
  await vscode.workspace.getConfiguration('zeo').update('server.path',extension.extensionPath + '/missing-server',vscode.ConfigurationTarget.Global);
  await eventually(() => extension.exports.status().some(s => s.state === 'failed'),'missing binary reports failure');
  await vscode.workspace.getConfiguration('zeo').update('server.path',process.env.ZEO_SMOKE_WRONG_SERVER,vscode.ConfigurationTarget.Global);
  await eventually(() => extension.exports.status().some(s => s.state === 'failed' && s.message.includes('Expected zeo-lsp')),'incompatible binary is rejected');
  await vscode.workspace.getConfiguration('zeo').update('server.path',undefined,vscode.ConfigurationTarget.Global);
  await eventually(() => extension.exports.status().some(s => s.state === 'running'),'bundled server recovers');
  await vscode.workspace.getConfiguration('zeo').update('server.enabled',false,vscode.ConfigurationTarget.Global);
  await eventually(() => extension.exports.status().every(s => s.state !== 'running'), 'disabled server stops');
  console.log('Packaged Zeo unsaved diagnostics, Unicode, fixes, bounded crash recovery, missing-binary recovery and shutdown passed.');
};
