import {spawnSync} from 'node:child_process';
import {mkdir,copyFile,readFile,cp,mkdtemp,rm} from 'node:fs/promises';
import path from 'node:path';
import {tmpdir} from 'node:os';
const platform = `${process.platform}-${process.arch}`;
const metadata = JSON.parse(await readFile('package.json','utf8'));
if (!metadata.zeoServerPlatforms.includes(platform)) throw new Error(`Native validation is required before packaging ${platform}.`);
function run(command,args,options={}) {
  const result = spawnSync(command,args,{stdio:'inherit',...options});
  if (result.error) throw result.error;
  return result.status ?? 1;
}
const args = process.argv.slice(2);
if (args.length && (args.length !== 2 || args[0] !== '--native-server')) {
  throw new Error('Usage: npm run package -- [--native-server PATH]');
}
const nativeServer = args.length ? path.resolve(args[1]) : undefined;
const executable = process.platform === 'win32' ? 'zeo-lsp.exe' : 'zeo-lsp';
const env = {...process.env,CARGO_TARGET_DIR:path.resolve('../../target/editor')};
if (!nativeServer) {
  if (process.platform === 'win32') env.RUSTFLAGS = `${env.RUSTFLAGS ?? ''} -C target-feature=+crt-static`;
  const status = run('cargo',['build','--locked','--release','--bin','zeo-lsp'],{cwd:'../..',env});
  if (status !== 0) process.exit(status);
}
const source = nativeServer ?? path.join(env.CARGO_TARGET_DIR,'release',executable);
const version = spawnSync(source,['--version'],{encoding:'utf8',windowsHide:true});
if (version.status !== 0 || version.stdout.trim() !== `zeo-lsp ${metadata.zeoServerVersion}`) throw new Error('Bundled server version differs from the client manifest.');
const vsce = path.resolve('node_modules/@vscode/vsce/vsce');
const output = path.resolve(`dist/zeo-${nativeServer ? 'native-' : ''}${platform}.vsix`);
const directory = nativeServer ? await mkdtemp(path.join(tmpdir(),'zeo-vsix-')) : process.cwd();
try {
  await mkdir(path.join(directory,'dist/server'),{recursive:true});
  if (nativeServer) {
    for (const file of ['package.json','README.md','language-configuration.json','syntaxes','dist/extension.cjs']) {
      await cp(file,path.join(directory,file),{recursive:true});
    }
  }
  await copyFile(source,path.join(directory,'dist/server',executable));
  process.exitCode = run(process.execPath,[vsce,'package','--no-dependencies','--skip-license','--target',platform,'--out',output],{cwd:directory});
} finally {
  if (nativeServer) await rm(directory,{recursive:true,force:true});
}
