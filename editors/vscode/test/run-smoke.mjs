import {downloadAndUnzipVSCode} from '@vscode/test-electron';
import {mkdir,mkdtemp,writeFile} from 'node:fs/promises';
import {spawn,spawnSync} from 'node:child_process';
import path from 'node:path';

const codeArg = process.argv.indexOf('--code');
const executable = codeArg >= 0 ? path.resolve(process.argv[codeArg+1]) : await downloadAndUnzipVSCode('1.90.0');
const directory = await mkdtemp(path.resolve('dist/smoke-'));
const extensions = path.join(directory,'extensions');
const user = path.join(directory,'user');
const driver = path.join(directory,'driver');
const untrusted = process.argv.includes('--untrusted');
const nested = process.argv.includes('--nested');
const workspace = path.join(directory,'workspace[1]{test}');
await mkdir(workspace,{recursive:true});
if (nested) {
  await mkdir(path.join(workspace,'nested'),{recursive:true});
  await mkdir(path.join(workspace,'.vscode'),{recursive:true});
  await writeFile(path.join(workspace,'.vscode','settings.json'),JSON.stringify({'zeo.comptimeInputs':{choice:'choice.txt'},'zeo.server.path':'ignored-workspace-override'}));
  await writeFile(path.join(workspace,'nested','package.toml'),"manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
  await writeFile(path.join(workspace,'nested','main.zeo'),'fn main() -> i32 { return comptime.input.choice(); }');
  await writeFile(path.join(workspace,'nested','choice.txt'),'true');
}
const wrongServer = path.join(directory,process.platform === 'win32' ? 'wrong-server.exe' : 'wrong-server');
if (!untrusted) {
  const compile = spawnSync('rustc',['test/wrong-version.rs','-o',wrongServer,...(process.platform === 'win32' ? ['-C','target-feature=+crt-static'] : [])],{stdio:'inherit',windowsHide:true});
  if (compile.error || compile.status !== 0) throw new Error('Could not build incompatible-server test fixture.');
}
await mkdir(driver,{recursive:true});
await writeFile(path.join(driver,'package.json'),JSON.stringify({name:'zeo-smoke-driver',publisher:'ctxshift',version:'0.0.1',engines:{vscode:'^1.90.0'}}));
await mkdir(path.join(user,'User'),{recursive:true});
await writeFile(path.join(user,'User','settings.json'),JSON.stringify({'telemetry.telemetryLevel':'off','update.mode':'none','extensions.autoUpdate':false,'workbench.startupEditor':'none','security.workspace.trust.enabled':untrusted,'security.workspace.trust.startupPrompt':'never'}));
const cliArg = process.argv.indexOf('--cli');
const cli = cliArg >= 0 ? path.resolve(process.argv[cliArg+1]) : path.join(path.dirname(executable),'resources','app','out','cli.js');
const install = spawnSync(executable,[cli,'--user-data-dir',user,'--extensions-dir',extensions,'--install-extension',path.resolve(`dist/zeo-${process.platform}-${process.arch}.vsix`),'--force'],{stdio:'inherit',windowsHide:true,env:{...process.env,ELECTRON_RUN_AS_NODE:'1'}});
if (install.status !== 0) throw new Error('Could not install packaged extension into isolated profile.');
const systemPath = process.platform === 'win32' ? path.join(process.env.SystemRoot,'System32') : '/usr/bin:/bin';
const args = [...(untrusted || nested ? [workspace] : []),'--user-data-dir',user,'--extensions-dir',extensions,'--skip-welcome','--skip-release-notes','--disable-updates','--disable-gpu','--no-sandbox',`--extensionDevelopmentPath=${driver}`,`--extensionTestsPath=${path.resolve('test/smoke.cjs')}`];
const env = {...process.env,PATH:systemPath,Path:systemPath,CC:'',CARGO_HOME:'',RUSTUP_HOME:'',ZEO_SMOKE_UNTRUSTED:untrusted ? '1' : '0',ZEO_SMOKE_WRONG_SERVER:wrongServer,ZEO_SMOKE_NESTED:nested ? workspace : ''};
delete env.ELECTRON_RUN_AS_NODE;
const child = spawn(executable,args,{stdio:'inherit',windowsHide:true,env});
await new Promise((resolve,reject) => {
  child.on('error',reject);
  child.on('exit',code => code === 0 ? resolve() : reject(new Error(`VS Code smoke test failed: ${code}`)));
});
