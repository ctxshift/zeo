import {stat} from 'node:fs/promises';
import * as path from 'node:path';

export async function newerCompilerInput(root: string, executable: string): Promise<string | undefined> {
  const binary = path.basename(executable);
  const parser = 'src/frontend/syntax/parser.rs';
  const server = 'src/bin/zeo-lsp.rs';
  const file = (name: string) => stat(path.join(root, name)).catch(() => undefined);
  const [serverSource, parserSource, active] = await Promise.all([
    file(server),
    file(parser),
    stat(executable).catch(() => undefined),
  ]);
  if (!serverSource?.isFile() || !parserSource?.isFile() || !active?.isFile()) return;
  const candidates = [
    server,
    'src/tools/lsp.rs',
    'src/tools/lsp/workspace.rs',
    'src/tools/lsp/std_namespace.rs',
    'src/tools/analysis.rs',
    parser,
    'src/frontend/syntax/lexer.rs',
    'src/frontend/syntax/expr.rs',
    'src/frontend/intrinsics.rs',
    'assets/std-ffi.zeo',
    'assets/std-mem.zeo',
    'assets/std-text.zeo',
    path.join('target', 'debug', binary), path.join('target', 'release', binary),
  ];
  const stats = await Promise.all(candidates.map(file));
  return candidates.find((_, index) => {
    const candidate = stats[index];
    return candidate?.isFile() && candidate.mtimeMs > active.mtimeMs;
  });
}
