import * as vscode from 'vscode';
import {execFile, spawn} from 'node:child_process';
import {promisify} from 'node:util';
import * as path from 'node:path';
import {LanguageClient, CloseAction, ErrorAction, State} from 'vscode-languageclient/node';

type Status = {name:string; state:string; pid?:number; message?:string};
let clients: LanguageClient[] = [];
let resources: vscode.Disposable[] = [];
let statuses: Status[] = [];
let queue = Promise.resolve();
let stopped = false;

async function stop() {
  for (const client of clients) await client.dispose();
  clients = [];
  for (const resource of resources) resource.dispose();
  resources = [];
  for (const status of statuses) status.state = 'stopped';
}

export async function activate(context: vscode.ExtensionContext) {
  const {newerCompilerInput} = await import('./staleness.mjs');
  const output = vscode.window.createOutputChannel('Zeo Language Server');
  context.subscriptions.push(output);
  let showedStaleWarning = false;
  const restart = () => {
    queue = queue.then(async () => {
      await stop();
      statuses = [];
      if (stopped) return;
      if (!vscode.workspace.isTrusted) {
        statuses.push({name:'Zeo',state:'untrusted',message:'Language analysis starts when workspace trust is granted.'});
        output.appendLine(statuses[0].message!);
        return;
      }
      for (const folder of [...(vscode.workspace.workspaceFolders ?? []), undefined]) {
        const config = vscode.workspace.getConfiguration('zeo',folder?.uri);
        if (!config.get<boolean>('server.enabled',true)) continue;
        const status: Status = {name:folder?.name ?? 'Loose and untitled files',state:'starting'};
        statuses.push(status);
        const override = config.inspect<string>('server.path')?.globalValue;
        const platform = `${process.platform}-${process.arch}`;
        if (!override && !context.extension.packageJSON.zeoServerPlatforms.includes(platform)) {
          status.state = 'unavailable';
          status.message = `Zeo analysis is unavailable on ${platform}; syntax highlighting remains active.`;
          output.appendLine(status.message);
          void vscode.window.showWarningMessage(status.message);
          continue;
        }
        const executable = override || context.asAbsolutePath(path.join('dist','server',process.platform === 'win32' ? 'zeo-lsp.exe' : 'zeo-lsp'));
        const libclangPath = config.inspect<string>('libclangPath')?.globalValue;
        const serverEnv = libclangPath ? {...process.env,LIBCLANG_PATH:libclangPath} : process.env;
        try {
          if (!path.isAbsolute(executable)) throw new Error('The custom server path must be absolute.');
          const version = await promisify(execFile)(executable,['--version'],{timeout:3000,windowsHide:true});
          const expected = `zeo-lsp ${context.extension.packageJSON.zeoServerVersion}`;
          if (version.stdout.trim() !== expected) throw new Error(`Expected ${expected}; received ${version.stdout.trim()}`);
          const info = await promisify(execFile)(executable, ['--build-info'], {
            timeout: 3000,
            windowsHide: true,
          }).catch(() => undefined);
          if (info?.stdout.trim()) output.appendLine(info.stdout.trim());

          if (!override && folder) {
            const newer = await newerCompilerInput(folder.uri.fsPath, executable);
            if (newer) {
              const warning = 'The bundled Zeo language server may be stale. Run mise run editor:install or set the user-level zeo.server.path, then run Zeo: Restart Language Server.';
              output.appendLine(folder.name + ': ' + newer + ' is newer than the bundled server. ' + warning);
              if (!showedStaleWarning) {
                showedStaleWarning = true;
                void vscode.window.showWarningMessage(warning);
              }
            }
          }

          const options: Record<string,unknown> = {};
          for (const key of ['manifest','target','packageCache','pointerBits','comptimeInputs','comptimeSteps','comptimeMemory','comptimeMilliseconds']) {
            const value = config.get(key);
            if (value !== undefined && value !== '') options[key] = value;
          }
          const watchers = [vscode.workspace.createFileSystemWatcher(folder ? new vscode.RelativePattern(folder,'**/{*.zeo,*.h,*.hh,*.hpp,*.hxx,*.inc,package.toml,package.lock}') : '**/{*.zeo,*.h,*.hh,*.hpp,*.hxx,*.inc,package.toml,package.lock}')];
          resources.push(...watchers);
          let crashes = 0;
          const owns = (document:vscode.TextDocument) => {
            const owner = vscode.workspace.getWorkspaceFolder(document.uri);
            return folder ? owner?.uri.toString() === folder.uri.toString() : document.isUntitled || !owner;
          };
          const client = new LanguageClient(`zeo-${statuses.length}`,`Zeo (${status.name})`,async () => {
            const child = spawn(executable,[],{windowsHide:true,stdio:'pipe',env:serverEnv});
            status.pid = child.pid;
            child.on('exit',() => { if (status.state === 'running') status.state = 'stopped'; });
            return child;
          },{
            workspaceFolder:folder,
            documentSelector:folder ? [{scheme:'file',language:'zeo',pattern:`${folder.uri.fsPath.replace(/\\/g,'/').replace(/[?*\[\]{}]/g,character => `[${character}]`)}/**/*`}] : [{scheme:'untitled',language:'zeo'},{scheme:'file',language:'zeo'}],
            middleware: {
              didOpen: async (document,next) => {
                if (owns(document)) return next(document);
              },
              provideHover:(document,position,token,next) => owns(document) ? next(document,position,token) : null,
              provideSignatureHelp:(document,position,context,token,next) => owns(document) ? next(document,position,context,token) : null,
              provideDefinition:(document,position,token,next) => owns(document) ? next(document,position,token) : null,
              provideCompletionItem:(document,position,context,token,next) => owns(document) ? next(document,position,context,token) : null,
              provideReferences:(document,position,options,token,next) => owns(document) ? next(document,position,options,token) : null,
              provideRenameEdits:(document,position,name,token,next) => owns(document) ? next(document,position,name,token) : null,
              prepareRename:(document,position,token,next) => owns(document) ? next(document,position,token) : null,
              provideDocumentFormattingEdits:(document,options,token,next) => owns(document) ? next(document,options,token) : null,
              provideDocumentSymbols:(document,token,next) => owns(document) ? next(document,token) : null,
              provideDocumentSemanticTokens:(document,token,next) => owns(document) ? next(document,token) : null,
              provideCodeActions:(document,range,context,token,next) => owns(document) ? next(document,range,context,token) : null,
            },
            initializationOptions:options,
            outputChannel:output,
            synchronize:{fileEvents:watchers},
            initializationFailedHandler:() => false,
            errorHandler:{
              error:() => ({action:ErrorAction.Shutdown}),
              closed:() => {
                const restart = ++crashes <= 2 && !stopped;
                status.state = restart ? 'restarting' : 'failed';
                output.appendLine(`${status.name}: server closed; ${restart ? 'restarting' : 'restart limit reached'}.`);
                return {action:restart ? CloseAction.Restart : CloseAction.DoNotRestart};
              },
            },
          });
          client.onDidChangeState(event => { if (event.newState === State.Running) status.state = 'running'; });
          clients.push(client);
          await client.start();
          status.state = 'running';
        } catch (error) {
          status.state = 'failed';
          status.message = String(error);
          output.appendLine(`${status.name}: ${status.message}`);
          void vscode.window.showWarningMessage('Zeo analysis could not start. See the Zeo Language Server output log. Syntax highlighting remains active.');
        }
      }
    }).catch(error => output.appendLine(String(error)));
    return queue;
  };
  context.subscriptions.push(
    vscode.commands.registerCommand('zeo.restartServer',restart),
    vscode.commands.registerCommand('zeo.showServerOutput',() => output.show()),
    vscode.commands.registerCommand('zeo.selectTarget',async () => {
      const document = vscode.window.activeTextEditor?.document;
      const folder = document && vscode.workspace.getWorkspaceFolder(document.uri);
      const config = vscode.workspace.getConfiguration('zeo',folder?.uri);
      const target = await vscode.window.showInputBox({title:'Zeo target',prompt:'Enter a target from package.toml. Leave empty to select from the open source file.',value:config.get('target','')});
      if (target !== undefined) await config.update('target',target,folder ? vscode.ConfigurationTarget.WorkspaceFolder : vscode.ConfigurationTarget.Global);
    }),
    vscode.workspace.onDidGrantWorkspaceTrust(restart),
    vscode.workspace.onDidChangeWorkspaceFolders(restart),
    vscode.workspace.onDidChangeConfiguration(event => { if (event.affectsConfiguration('zeo')) void restart(); }),
  );
  await restart();
  return {status:() => statuses.map(status => ({...status}))};
}

export async function deactivate() { stopped = true; await queue; await stop(); }
