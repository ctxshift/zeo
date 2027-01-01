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
const multi = process.argv.includes('--multi-root');
const native = process.argv.includes('--native');
const workspace = path.join(directory,'workspace[1]{test}');
await mkdir(workspace,{recursive:true});
let workspaceArgument=workspace;
const nativeProject = nested ? path.join(workspace,'nested') : workspace;
if (native && !multi) {
  await mkdir(path.join(nativeProject,'src','app'),{recursive:true});
  if (nested) {
    await mkdir(path.join(workspace,'.vscode'),{recursive:true});
    await writeFile(path.join(workspace,'.vscode','settings.json'),JSON.stringify({
      'zeo.manifest':'nested/package.toml','zeo.pointerBits':16,'zeo.server.path':'ignored-workspace-override',
    }));
  }
  await writeFile(path.join(nativeProject,'package.toml'),"manifest-version = 1\n[package]\nname = \"app\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n");
  await writeFile(path.join(nativeProject,'src','app','answer.zeo'),'fn answer()->i32 { return 42; }\n');
  await writeFile(path.join(nativeProject,'src','app','main.zeo'),'/* \u{1F980} */ fn main()->i32 {return answer();}\n');
}
if (multi) {
  for (const [name,bits] of [['small',16],['large',64]]) {
    const folder=path.join(workspace,name);
    await mkdir(path.join(folder,'.vscode'),{recursive:true});
    await writeFile(path.join(folder,'.vscode','settings.json'),JSON.stringify({'zeo.pointerBits':bits}));
    const result = native && bits === 64 ? 'true' : '0';
    await writeFile(path.join(folder,'main.zeo'), 'fn main()->i32 { const value:usize=65536; return ' + result + '; }');
  }
  workspaceArgument=path.join(workspace,'test.code-workspace');
  await writeFile(workspaceArgument,JSON.stringify({folders:[{path:'small'},{path:'large'}]}));
}
if (nested && !native) {
  await mkdir(path.join(workspace,'nested'),{recursive:true});
  await mkdir(path.join(workspace,'.vscode'),{recursive:true});
  await writeFile(path.join(workspace,'.vscode','settings.json'),JSON.stringify({'zeo.comptimeInputs':{choice:'choice.txt'},'zeo.server.path':'ignored-workspace-override'}));
  await writeFile(path.join(workspace,'nested','package.toml'),"manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
  await writeFile(path.join(workspace,'nested','main.zeo'),'fn main() -> i32 { return comptime.input.choice(); }');
  await writeFile(path.join(workspace,'nested','choice.txt'),'true');
}
const wrongServer = path.join(directory,process.platform === 'win32' ? 'wrong-server.exe' : 'wrong-server');
if (!untrusted && !native) {
  const compile = spawnSync('rustc',['test/wrong-version.rs','-o',wrongServer,...(process.platform === 'win32' ? ['-C','target-feature=+crt-static'] : [])],{stdio:'inherit',windowsHide:true});
  if (compile.error || compile.status !== 0) throw new Error('Could not build incompatible-server test fixture.');
}
await mkdir(driver,{recursive:true});
await writeFile(path.join(driver,'package.json'),JSON.stringify({name:'zeo-smoke-driver',publisher:'ctxshift',version:'0.0.1',engines:{vscode:'^1.90.0'}}));
await mkdir(path.join(user,'User'),{recursive:true});
const settings={'telemetry.telemetryLevel':'off','update.mode':'none','extensions.autoUpdate':false,'workbench.startupEditor':'none','security.workspace.trust.enabled':untrusted,'security.workspace.trust.startupPrompt':'never'};
if (process.env.ZEO_SMOKE_LIBCLANG_PATH) settings['zeo.libclangPath']=process.env.ZEO_SMOKE_LIBCLANG_PATH;
await writeFile(path.join(user,'User','settings.json'),JSON.stringify(settings));
const cliArg = process.argv.indexOf('--cli');
const resources = process.platform === 'darwin' ? '../Resources' : 'resources';
const cli = cliArg >= 0 ? path.resolve(process.argv[cliArg+1]) : path.join(path.dirname(executable),resources,'app','out','cli.js');
const install = spawnSync(executable,[cli,'--user-data-dir',user,'--extensions-dir',extensions,'--install-extension',path.resolve(`dist/zeo-${native ? 'native-' : ''}${process.platform}-${process.arch}.vsix`),'--force'],{stdio:'inherit',windowsHide:true,env:{...process.env,ELECTRON_RUN_AS_NODE:'1'}});
if (install.status !== 0) throw new Error('Could not install packaged extension into isolated profile.');
const emptyPath=path.join(directory,'empty-path');
await mkdir(emptyPath);
const systemPath = process.platform === 'win32' ? path.join(process.env.SystemRoot,'System32') : emptyPath;
const args = [...(untrusted || nested || multi || native ? [workspaceArgument] : []),'--user-data-dir',user,'--extensions-dir',extensions,'--skip-welcome','--skip-release-notes','--disable-updates','--disable-gpu','--no-sandbox',`--extensionDevelopmentPath=${driver}`,`--extensionTestsPath=${path.resolve('test/smoke.cjs')}`];
const env = {...process.env,PATH:systemPath,Path:systemPath,CC:'',CARGO_HOME:'',RUSTUP_HOME:'',ZEO_SMOKE_MULTI:multi ? workspace : '',ZEO_SMOKE_UNTRUSTED:untrusted ? '1' : '0',ZEO_SMOKE_WRONG_SERVER:wrongServer,ZEO_SMOKE_NESTED:nested ? workspace : '',ZEO_SMOKE_NATIVE:native ? nativeProject : ''};
if (process.env.ZEO_SMOKE_LIBCLANG_PATH) {
  env.LIBCLANG_PATH=path.join(directory,'missing-libclang');
  env.ZEO_SMOKE_CPP_ROOT=workspace;
}
env.ZEO_SMOKE_REFERENCE = process.argv.includes('--reference') ? '1' : '0';
delete env.ELECTRON_RUN_AS_NODE;
const child = spawn(executable,args,{stdio:'inherit',windowsHide:true,env});
await new Promise((resolve,reject) => {
  child.on('error',reject);
  child.on('exit',code => code === 0 ? resolve() : reject(new Error(`VS Code smoke test failed: ${code}`)));
});
