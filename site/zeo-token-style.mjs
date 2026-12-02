const palette = [
  [/^comment/, 'comment'], [/^string|^constant.character/, 'string'],
  [/^constant/, 'constant'], [/^entity.name.function/, 'function'],
  [/^support.type|^entity.name.type|^variable.language/, 'type'],
  [/namespace/, 'namespace'], [/^storage|^keyword.control/, 'keyword'],
];

export function zeoTokenStyle(scope) {
  return palette.find(([pattern]) => pattern.test(scope))?.[1];
}
