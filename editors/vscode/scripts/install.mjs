import { spawnSync } from 'node:child_process';
import { access } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const platform = process.platform + '-' + process.arch;
const filename = 'zeo-' + platform + '.vsix';
await access(new URL('../dist/' + filename, import.meta.url));

// VS Code installs code.cmd on Windows. Keep the arguments relative and fixed
// so cmd.exe does not interpret characters in the absolute checkout path.
const result = spawnSync('code', ['--install-extension', 'dist/' + filename, '--force'], {
  cwd: fileURLToPath(new URL('..', import.meta.url)),
  shell: process.platform === 'win32',
  stdio: 'inherit',
});
if (result.error) throw result.error;
if (result.status !== 0) process.exitCode = result.status ?? 1;
