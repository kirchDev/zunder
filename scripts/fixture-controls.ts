import { strict as assert } from 'node:assert';
import { spawnSync } from 'node:child_process';
import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

const cache = process.env.ZUNDER_FIXTURE_CACHE;
assert(cache, 'Use a complete ZUNDER_FIXTURE_CACHE for the negative controls');
const dir = mkdtempSync(join(tmpdir(), 'controls-'));
const runner = resolve('scripts/check-fixtures.ts');

function replay(...args: string[]) {
  const result = spawnSync(process.execPath, [...args, runner], {
    cwd: dir,
    env: { ZUNDER_FIXTURE_CACHE: join(dir, 'cache') },
    encoding: 'utf8',
    timeout: 60000
  });
  if (result.error) throw result.error;
  return result;
}

try {
  cpSync('fixtures', join(dir, 'fixtures'), { recursive: true });
  for (const name of Object.keys(
    JSON.parse(readFileSync('fixtures/releases.json', 'utf8'))
  )) {
    assert.match(name, /^[a-z0-9_-]+\.tar\.gz$/);
    cpSync(join(cache, name), join(dir, 'cache', name));
  }
  const clean = replay();
  assert.equal(clean.status, 0, clean.stderr);
  for (const [suite, label, path, value] of [
    ['cases', 'bumpthis next', ['stdout'], '1.3.0 (minor)!'],
    ['cases', 'bumpthis invalid', ['status'], 1],
    ['cases', 'forgemap init', ['changes', 0, 'after', 'mode'], '644'],
    ['cases', 'bumpthis mcp', ['stdout', 2], '{}\n'],
    ['cases', 'forgemap mcp', [], null],
    ['archives', 'gitignore-sync-aarch64-apple-darwin.tar.gz', ['mode'], '644']
  ] as const) {
    const field = [suite, label, ...path].join('.');
    await test('reject drift in ' + field, () => {
      const file = join(dir, 'fixtures/expected', suite + '.json');
      const original = readFileSync(file, 'utf8');
      const data = JSON.parse(original);
      let parent = data;
      const keys = [label, ...path];
      const last = keys.pop()!;
      for (const key of keys) parent = parent[key];
      if (value === null) delete parent[last];
      else parent[last] = value;
      writeFileSync(file, JSON.stringify(data));
      try {
        const { status, stderr } = replay();
        assert.equal(status, 1);
        assert.ok(stderr.includes('drift: ' + field + ' differs'), stderr);
      } finally {
        writeFileSync(file, original);
      }
    });
  }
  await test('snapshot keeps the opened file when its path is replaced', () => {
    const preload = join(dir, 'replace.cjs');
    writeFileSync(
      preload,
      `const fs = require('node:fs');
const read = fs.readFileSync;
let swapped = false;
fs.readFileSync = (file, ...args) => {
  const path = typeof file === 'number' ? fs.readlinkSync('/proc/self/fd/' + file) : file;
  if (!swapped && String(path).endsWith('/forgemap.config.yaml')) {
    swapped = true;
    fs.renameSync(path, path + '.old');
    fs.symlinkSync(process.cwd() + '/fixtures/releases.json', path);
    console.log('replaced config');
  }
  return read(file, ...args);
};
require('node:module').syncBuiltinESMExports();`
    );
    const { status, stdout, stderr } = replay('--require', preload);
    assert.ok(stdout.includes('replaced config'), stdout);
    assert.equal(status, 0, stderr);
  });
  await test('reject corrupt input before starting any case', () => {
    const name = 'gitignore-sync-x86_64-unknown-linux-musl.tar.gz';
    const file = join(dir, 'cache', name);
    const bytes = readFileSync(file);
    bytes[0] ^= 1;
    writeFileSync(file, bytes);
    const { status, stdout, stderr } = replay();
    assert.equal(status, 1);
    assert.ok(stderr.includes('integrity: ' + name), stderr);
    assert.equal(stdout, '');
  });
} finally {
  rmSync(dir, { recursive: true, force: true });
}
