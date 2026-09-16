import {spawnSync} from 'node:child_process';
import {mkdir,copyFile,readFile} from 'node:fs/promises';
import path from 'node:path';
const platform = `${process.platform}-${process.arch}`;
const metadata = JSON.parse(await readFile('package.json','utf8'));
if (!metadata.zeoServerPlatforms.includes(platform)) throw new Error(`Native validation is required before packaging ${platform}.`);
function run(command,args,options={}) {
  const result = spawnSync(command,args,{stdio:'inherit',...options});
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
const env = {...process.env,CARGO_TARGET_DIR:path.resolve('../../target/editor')};
if (process.platform === 'win32') env.RUSTFLAGS = `${env.RUSTFLAGS ?? ''} -C target-feature=+crt-static`;
run('cargo',['build','--locked','--release','--bin','zeo-lsp'],{cwd:'../..',env});
const executable = process.platform === 'win32' ? 'zeo-lsp.exe' : 'zeo-lsp';
const source = path.join(env.CARGO_TARGET_DIR,'release',executable);
const version = spawnSync(source,['--version'],{encoding:'utf8',windowsHide:true});
if (version.status !== 0 || version.stdout.trim() !== `zeo-lsp ${metadata.zeoServerVersion}`) throw new Error('Bundled server version differs from the client manifest.');
await mkdir('dist/server',{recursive:true});
await copyFile(source,`dist/server/${executable}`);
run(process.execPath,['node_modules/@vscode/vsce/vsce','package','--no-dependencies','--skip-license','--target',platform,'--out',`dist/zeo-${platform}.vsix`]);
