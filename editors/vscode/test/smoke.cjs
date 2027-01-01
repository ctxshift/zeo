const assert = require('node:assert/strict');
const vscode = require('vscode');

async function eventually(predicate, message) {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    try { if (await predicate()) return; }
    catch (error) { if (error.name !== 'Canceled' && error.message !== 'Canceled') throw error; }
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
  if (process.env.ZEO_SMOKE_NATIVE && process.env.ZEO_SMOKE_MULTI) {
    const path = require('node:path');
    for (const [name, diagnostic] of [['small', true], ['large', false]]) {
      const uri = vscode.Uri.file(path.join(process.env.ZEO_SMOKE_MULTI,name,'main.zeo'));
      const document = await vscode.workspace.openTextDocument(uri);
      const editor = await vscode.window.showTextDocument(document);
      await eventually(async () => {
        const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider',uri);
        return symbols?.length === 1 && symbols[0].name === 'main';
      }, 'the owning native server supplies the document symbols');
      if (diagnostic) {
        await eventually(() => vscode.languages.getDiagnostics(uri).some(issue => issue.message.includes('usize')),
          '16-bit target reports overflow');
      } else {
        await eventually(() => vscode.languages.getDiagnostics(uri).some(issue => issue.source === 'zeo'),
          '64-bit target analyzes the open overlay');
        const at = document.positionAt(document.getText().indexOf('true'));
        assert.ok(await editor.edit(edit => edit.replace(new vscode.Range(at, at.translate(0,4)), '0')));
        await eventually(() => vscode.languages.getDiagnostics(uri).length === 0,'64-bit target accepts 65536');
      }
    }
    assert.equal(extension.exports.status().filter(status=>status.state==='running').length,3);
    console.log('Native multi-root target settings and feature ownership passed.');
    return;
  }
  if (process.env.ZEO_SMOKE_NATIVE) {
    const path = require('node:path');
    const fs = require('node:fs/promises');
    const root = process.env.ZEO_SMOKE_NATIVE;
    const main = path.join(root,'src','app','main.zeo');
    const sibling = path.join(root,'src','app','answer.zeo');
    const document = await vscode.workspace.openTextDocument(vscode.Uri.file(main));
    const editor = await vscode.window.showTextDocument(document);
    const original = document.getText();
    const position = new vscode.Position(0, original.indexOf('answer()'));
    await eventually(async () => {
      const result = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', document.uri, position);
      return result?.length === 1 && result[0].uri.toString() === vscode.Uri.file(sibling).toString();
    }, 'installed native server resolves the closed sibling');
    const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', document.uri);
    assert.ok(symbols.some(symbol => symbol.name === 'main'), 'native document symbols');
    const tokens = await vscode.commands.executeCommand('vscode.provideDocumentSemanticTokens', document.uri);
    assert.ok(tokens.data.length > 0, 'native semantic tokens');
    const formatting = await vscode.commands.executeCommand('vscode.executeFormatDocumentProvider', document.uri, {insertSpaces:true,tabSize:4});
    if (process.env.ZEO_SMOKE_REFERENCE === '1') {
      assert.equal(formatting,undefined,'Rust reference has no formatting provider');
    } else {
      assert.ok(formatting.length > 0,'native formatter edits');
      let formatted = original;
      for (const edit of [...formatting].sort((a,b) => b.range.start.compareTo(a.range.start))) {
        formatted = formatted.slice(0,document.offsetAt(edit.range.start)) + edit.newText + formatted.slice(document.offsetAt(edit.range.end));
      }
      assert.ok(formatted.includes('    return answer();'),'native formatter indents the return');
    }
    const word = new vscode.Range(position, position.translate(0, 'answer'.length));
    assert.ok(await editor.edit(edit => edit.replace(word, 'broken')));
    await eventually(() => vscode.languages.getDiagnostics(document.uri).some(issue => issue.source === 'zeo'), 'native invalid overlay diagnostic');
    const issue = vscode.languages.getDiagnostics(document.uri)[0];
    assert.equal(issue.range.start.character, position.character);
    assert.ok(await editor.edit(edit => edit.replace(new vscode.Range(position, position.translate(0, 'broken'.length)), 'answer')));
    await eventually(() => vscode.languages.getDiagnostics(document.uri).length === 0, 'native diagnostic recovery');
    if (process.env.ZEO_SMOKE_NESTED) {
      const whole = new vscode.Range(0,0,document.lineCount,0);
      assert.ok(await editor.edit(edit => edit.replace(whole, 'fn main()->i32 { const value: usize = 65536; return 0; }')));
      await eventually(() => vscode.languages.getDiagnostics(document.uri).some(issue => issue.message.includes('usize')),
        'nested package applies 16-bit pointer width');
      assert.ok(await editor.edit(edit => edit.replace(new vscode.Range(0,0,document.lineCount,0),original)));
      await eventually(() => vscode.languages.getDiagnostics(document.uri).length === 0,'nested diagnostics recover');
    }
    assert.equal(await fs.readFile(main,'utf8'),original,'editor overlay leaves on-disk source intact');
    await vscode.commands.executeCommand('zeo.restartServer');
    assert.ok(extension.exports.status().some(status => status.state === 'running'), 'native server restarts');
    await vscode.workspace.getConfiguration('zeo').update('server.enabled',false,vscode.ConfigurationTarget.Global);
    await eventually(() => extension.exports.status().every(status => status.state !== 'running'), 'native server stops');
    console.log('Packaged native diagnostics, UTF-16, navigation, symbols, highlighting and lifecycle passed.');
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
  if (process.env.ZEO_SMOKE_MULTI) {
    const path=require('node:path');
    const small=await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(process.env.ZEO_SMOKE_MULTI,'small','main.zeo')));
    const large=await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(process.env.ZEO_SMOKE_MULTI,'large','main.zeo')));
    await vscode.window.showTextDocument(small);
    await eventually(()=>vscode.languages.getDiagnostics(small.uri).length>0,'small target reports overflow');
    await vscode.window.showTextDocument(large);
    await eventually(async () => (await vscode.commands.executeCommand('vscode.executeHoverProvider',large.uri,new vscode.Position(0,24)))?.some(hover=>hover.contents.some(content=>String(content.value??content).includes('usize'))),'large target semantic analysis ready');
    assert.equal(vscode.languages.getDiagnostics(large.uri).length,0);
    assert.equal(extension.exports.status().filter(status=>status.state==='running').length,3);
    const hover=await vscode.commands.executeCommand('vscode.executeHoverProvider',large.uri,new vscode.Position(0,24));
    assert.equal(hover.length,1,'only the owning workspace supplies editor features');
    await eventually(async () => (await vscode.commands.executeCommand('vscode.provideDocumentSemanticTokens',large.uri))?.data.length>0,'owning workspace supplies semantic tokens');
    console.log('Multi-root target settings and feature ownership passed.');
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
  const replace = async text => {
    const change=new vscode.WorkspaceEdit();
    change.replace(document.uri,new vscode.Range(0,0,document.lineCount,0),text);
    assert.ok(await vscode.workspace.applyEdit(change));
  };
  await replace('test "named case" {');
  await eventually(() => vscode.languages.getDiagnostics(document.uri).length > 0, 'incomplete named test is analyzed');
  await replace('test "named case" {}');
  await eventually(() => vscode.languages.getDiagnostics(document.uri).length === 0, 'named test declaration is accepted');
  await replace('fn answer()->i32 {return 42;} fn main()->i32 { const value=answer(); return value; }');
  const usage=document.getText().lastIndexOf('value;');
  await eventually(async () => (await vscode.commands.executeCommand('vscode.executeHoverProvider',document.uri,new vscode.Position(0,usage)))?.some(hover => hover.contents.some(content => String(content.value ?? content).includes('i32'))),'semantic hover');
  const definitions=await vscode.commands.executeCommand('vscode.executeDefinitionProvider',document.uri,new vscode.Position(0,document.getText().lastIndexOf('answer()')));
  assert.equal(definitions.length,1,'resolved definition');
  const references=await vscode.commands.executeCommand('vscode.executeReferenceProvider',document.uri,new vscode.Position(0,usage));
  assert.ok(references.length>=1,'resolved references');
  const rename=await vscode.commands.executeCommand('vscode.executeDocumentRenameProvider',document.uri,new vscode.Position(0,usage),'result');
  assert.equal(rename.get(document.uri).length,2,'rename only declaration and resolved use');
  assert.ok(await vscode.workspace.applyEdit(rename));
  await eventually(async () => (await vscode.commands.executeCommand('vscode.provideDocumentSemanticTokens',document.uri))?.data.length>0,'semantic tokens');
  await replace('fn main()->i32 { const value=42; return va; }');
  await eventually(() => vscode.languages.getDiagnostics(document.uri).length>0,'completion fixture analyzed');
  const completions=await vscode.commands.executeCommand('vscode.executeCompletionItemProvider',document.uri,new vscode.Position(0,document.getText().indexOf('va;')+2));
  assert.ok(completions.items.some(item => item.label==='value'),'checker completion');
  if (process.env.ZEO_SMOKE_CPP_ROOT) {
    const path=require('node:path');
    const fs=require('node:fs/promises');
    const root=process.env.ZEO_SMOKE_CPP_ROOT;
    const header=path.join(root,'math.hpp');
    const source=path.join(root,'main.zeo');
    const text='cpp import math from "math.hpp";\nfn main() -> i32 { unsafe { return math.answer(); } }\n';
    await fs.writeFile(header,'namespace demo { inline int answer() noexcept { return 42; } }\n');
    await fs.writeFile(source,text);
    const cppDocument=await vscode.workspace.openTextDocument(vscode.Uri.file(source));
    await vscode.window.showTextDocument(cppDocument);
    const at=new vscode.Position(1,text.split('\n')[1].indexOf('answer')+2);
    await eventually(async () => {
      const definitions=await vscode.commands.executeCommand('vscode.executeDefinitionProvider',cppDocument.uri,at);
      return definitions?.length===1 && vscode.languages.getDiagnostics(cppDocument.uri).length===0;
    },'configured libclang overrides stale inherited path for C++ imports');
  }
  await replace('fn main()->i32 { return 42 }');
  await eventually(() => vscode.languages.getDiagnostics(document.uri).some(d => d.message.includes(";")),'quick fix fixture analyzed');
  const fixes=await vscode.commands.executeCommand('vscode.executeCodeActionProvider',document.uri,new vscode.Range(0,0,0,document.getText().length),vscode.CodeActionKind.QuickFix.value);
  const fix=fixes.find(action => action.isPreferred && action.edit);
  assert.ok(fix,'machine-applicable compiler fix');
  assert.ok(await vscode.workspace.applyEdit(fix.edit));
  await eventually(() => vscode.languages.getDiagnostics(document.uri).length===0,'selected quick fix repairs source');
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
  console.log('Packaged Zeo diagnostics, Unicode, hover, navigation, references, rename, completion, quick fixes, semantic tokens, bounded crash recovery and shutdown passed.');
};
