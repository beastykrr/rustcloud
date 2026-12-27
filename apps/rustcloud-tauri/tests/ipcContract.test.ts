import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const root = fileURLToPath(new URL('../', import.meta.url));

function files(dir: string, pattern: RegExp): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    const path = join(dir, entry.name);
    return entry.isDirectory() ? files(path, pattern) : pattern.test(entry.name) ? [path] : [];
  });
}

type Argument = { key: string; optional: boolean };
type Commands = Map<string, Argument[]>;

// Read the command signature, not the return type or body. State<'_, AppState>
// and other generic types can contain commas that do not separate arguments.
function rustArgs(source: string, start: number): string[] {
  const args: string[] = [];
  let depth = 0;
  let from = start;
  for (let i = start; i < source.length; i++) {
    const c = source[i];
    if (c === ')' && depth === 0) {
      const last = source.slice(from, i).trim();
      if (last) args.push(last);
      return args;
    }
    if (c === ',' && depth === 0) {
      args.push(source.slice(from, i).trim());
      from = i + 1;
    } else if ('(<[{'.includes(c)) depth++;
    else if (')>]}'.includes(c)) depth--;
  }
  throw new Error('Unterminated Rust command signature');
}

function commandsFrom(source: string): Commands {
  const commands: Commands = new Map();
  const attr = /^[ \t]*#\[\s*(?:tauri::)?command\b(?:\(([^)]*)\))?\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)\s*\(/gm;
  for (const match of source.matchAll(attr)) {
    const [, options = '', name] = match;
    const casing = /\brename_all\s*=\s*"([^"]+)"/.exec(options)?.[1] ?? 'camelCase';
    assert.ok(['camelCase', 'snake_case'].includes(casing), 'Unknown argument casing on ' + name);
    const args: Argument[] = [];
    for (const arg of rustArgs(source, match.index + match[0].length)) {
      const part = /^(?:mut\s+)?(?:r#)?(\w+)\s*:\s*([\s\S]+)$/.exec(arg);
      assert.ok(part, 'Unsupported Rust argument in ' + name + ': ' + arg);
      const [, ident, type] = part;
      const base = /^(?:&(?:'\w+)?\s*(?:mut\s+)?)?(?:[\w]+::)*(\w+)/.exec(type)?.[1];
      // These types are supplied by Tauri, never serialized into the JS payload.
      if (['State', 'AppHandle', 'Window', 'Webview', 'WebviewWindow', 'Request'].includes(base ?? '')) continue;
      const key = casing === 'snake_case' ? ident : ident.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase());
      args.push({ key, optional: base === 'Option' });
    }
    assert.ok(!commands.has(name), 'Duplicate command: ' + name);
    commands.set(name, args);
  }
  return commands;
}

function checkPayload(args: Argument[], keys: string[], where: string) {
  const allowed = new Set(args.map(arg => arg.key));
  for (const key of keys) assert.ok(allowed.has(key), where + ': unexpected IPC key "' + key + '"');
  for (const { key, optional } of args) {
    if (!optional) assert.ok(keys.includes(key), where + ': missing required IPC key "' + key + '"');
  }
  assert.equal(keys.length, new Set(keys).size, where + ': duplicate IPC key');
}

test('IPC contract distinguishes default camelCase, explicit snake_case, optional and injected arguments', () => {
  const commands = commandsFrom([
    '#[tauri::command]',
    "fn play_context(state: tauri::State<'_, AppState>, tracks: Vec<Track>, start_index: usize) {}",
    '#[tauri::command(rename_all = "snake_case")]',
    'pub async fn page(app: tauri::AppHandle, user_id: u64, next_cursor: Option<String>) {}',
  ].join('\n'));
  assert.deepEqual(commands.get('play_context'), [{ key: 'tracks', optional: false }, { key: 'startIndex', optional: false }]);
  assert.deepEqual(commands.get('page'), [{ key: 'user_id', optional: false }, { key: 'next_cursor', optional: true }]);
  assert.throws(() => checkPayload(commands.get('play_context')!, ['tracks', 'start_index'], 'play_context'), /unexpected IPC key/);
  assert.throws(() => checkPayload(commands.get('play_context')!, ['tracks'], 'play_context'), /missing required IPC key/);
  checkPayload(commands.get('page')!, ['user_id'], 'page');
});

test('every frontend invoke matches its registered Tauri command and wire argument names', () => {
  const commands: Commands = new Map();
  const registered = new Set<string>();
  for (const path of files(join(root, 'src-tauri', 'src'), /\.rs$/)) {
    const source = readFileSync(path, 'utf8').replace(/^[ \t]*\/\/.*$/gm, '');
    for (const [name, args] of commandsFrom(source)) {
      assert.ok(!commands.has(name), 'Duplicate IPC command: ' + name);
      commands.set(name, args);
    }
    for (const handler of source.matchAll(/\bgenerate_handler!\s*\[([\s\S]*?)\]/g)) {
      for (const part of handler[1].split(',').map(s => s.trim()).filter(Boolean)) {
        assert.match(part, /^(?:\w+::)*\w+$/, 'Unsupported command registration: ' + part);
        registered.add(part.split('::').at(-1)!);
      }
    }
  }
  assert.ok(registered.size > 0, 'No Tauri commands registered');
  assert.deepEqual([...registered].sort(), [...commands.keys()].sort(), 'Rust commands and registrations differ');

  const called = new Set<string>();
  for (const path of files(join(root, 'src'), /\.(?:[jt]sx?)$/)) {
    const source = ts.createSourceFile(path, readFileSync(path, 'utf8'), ts.ScriptTarget.Latest, true);
    const direct = new Set<string>();
    const namespaces = new Set<string>();
    for (const stmt of source.statements) {
      if (!ts.isImportDeclaration(stmt) || !ts.isStringLiteral(stmt.moduleSpecifier) || stmt.moduleSpecifier.text !== '@tauri-apps/api/core') continue;
      const bindings = stmt.importClause?.namedBindings;
      if (bindings && ts.isNamespaceImport(bindings)) namespaces.add(bindings.name.text);
      else if (bindings && ts.isNamedImports(bindings)) {
        for (const spec of bindings.elements) if ((spec.propertyName ?? spec.name).text === 'invoke') direct.add(spec.name.text);
      }
    }
    function visit(node: ts.Node) {
      if (ts.isCallExpression(node)) {
        const callee = node.expression;
        const isInvoke = (ts.isIdentifier(callee) && direct.has(callee.text)) ||
          (ts.isPropertyAccessExpression(callee) && ts.isIdentifier(callee.expression) &&
           namespaces.has(callee.expression.text) && callee.name.text === 'invoke');
        if (isInvoke) {
          const [command, payload] = node.arguments;
          const line = source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1;
          const site = relative(root, path) + ':' + line;
          assert.ok(command && ts.isStringLiteralLike(command), site + ': use a literal IPC command name');
          const name = command.text;
          const args = commands.get(name);
          assert.ok(args && registered.has(name), site + ': unknown IPC command "' + name + '"');
          const keys: string[] = [];
          if (payload) {
            assert.ok(ts.isObjectLiteralExpression(payload), site + ': use a literal IPC payload for ' + name);
            for (const prop of payload.properties) {
              assert.ok(ts.isPropertyAssignment(prop) || ts.isShorthandPropertyAssignment(prop), site + ': use explicit or shorthand IPC keys');
              assert.ok(ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name), site + ': use static IPC keys');
              keys.push(prop.name.text);
            }
          }
          checkPayload(args, keys, site + ' ' + name);
          called.add(name);
        }
      }
      ts.forEachChild(node, visit);
    }
    visit(source);
  }
  assert.deepEqual([...called].sort(), [...registered].sort(), 'Missing frontend wrapper for a registered command');
});
