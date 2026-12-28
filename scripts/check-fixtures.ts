import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { gunzipSync } from 'node:zlib';
import { isDeepStrictEqual } from 'node:util';
import { createHash } from 'node:crypto';
import {
  constants,
  closeSync,
  openSync,
  fstatSync,
  readSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { join, resolve } from 'node:path';

// Keep coverage independent of the pins and recorded expectations.
const releases = {
  bumpthis: 'bumpthis-v0.12.0',
  forgemap: 'v0.27.0',
  'gitignore-sync': 'v0.13.0'
};
const native = 'x86_64-unknown-linux-musl';
const targets = [
  'aarch64-apple-darwin',
  'aarch64-unknown-linux-musl',
  'x86_64-apple-darwin',
  'x86_64-pc-windows-msvc',
  native
];

type Pin = { size: number; sha256: string };
const pins: Record<string, Pin> = JSON.parse(
  readFileSync('fixtures/releases.json', 'utf8')
);

function check(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

async function download(url: string, size: number) {
  const signal = AbortSignal.timeout(60000);
  const options = { signal, redirect: 'manual', credentials: 'omit' } as const;
  let response = await fetch(url, options);
  if (response.status === 302) {
    const location = new URL(response.headers.get('location') ?? '');
    await response.body?.cancel();
    check(
      location.origin === 'https://release-assets.githubusercontent.com' &&
        !location.username &&
        !location.password,
      'unexpected redirect'
    );
    response = await fetch(location, options);
  }
  check(response.status === 200 && response.body, 'HTTP ' + response.status);
  const bytes = Buffer.alloc(size);
  let offset = 0;
  for await (const chunk of response.body) {
    check(offset + chunk.length <= size, 'oversized asset');
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  return bytes.subarray(0, offset);
}

function cached(cache: string, name: string, size: number) {
  let fd;
  try {
    fd = openSync(
      join(cache, name),
      constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK
    );
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
    throw error;
  }
  try {
    const stat = fstatSync(fd);
    check(stat.isFile() && stat.size === size, 'invalid cache entry or size');
    const buffer = Buffer.alloc(size);
    let offset = 0;
    while (offset < size) {
      const count = readSync(fd, buffer, offset, size - offset, null);
      check(count > 0, 'short read');
      offset += count;
    }
    return buffer;
  } finally {
    closeSync(fd);
  }
}

async function archive(tool: string, tag: string, name: string) {
  const pin = pins[name];
  check(
    pin &&
      Number.isSafeInteger(pin.size) &&
      pin.size > 0 &&
      pin.size <= 10000000 &&
      /^[a-f0-9]{64}$/.test(pin.sha256),
    name + ': missing or invalid pin'
  );
  const cache = process.env.ZUNDER_FIXTURE_CACHE;
  const url = `https://github.com/kirchDev/${tool}/releases/download/${tag}/${name}`;
  let bytes;
  try {
    bytes =
      (cache ? cached(cache, name, pin.size) : undefined) ??
      (await download(url, pin.size));
  } catch (error) {
    throw new Error(`infrastructure: ${name}: ${error}`);
  }
  check(
    bytes.length === pin.size &&
      createHash('sha256').update(bytes).digest('hex') === pin.sha256,
    'integrity: ' + name + ': SHA-256 or size mismatch'
  );
  return bytes;
}

// These releases each ship a single regular file. Accept only that layout,
// including on platforms whose binaries we never write to disk.
function inspect(name: string, path: string, bytes: Buffer) {
  const tar = gunzipSync(bytes, { maxOutputLength: 32 * 1024 * 1024 });
  const header = tar.subarray(0, 512);
  const octal = (start: number, length: number) => {
    const field = header
      .toString('latin1', start, start + length)
      .replace(/[\0 ]+$/, '');
    check(/^[0-7]+$/.test(field), name + ': invalid tar number');
    return parseInt(field, 8);
  };
  const expected = Buffer.alloc(100);
  expected.write(path);
  check(
    header.subarray(0, 100).equals(expected) &&
      header[156] === 48 &&
      header.subarray(157, 257).every((b) => !b) &&
      header.subarray(345).every((b) => !b),
    name + ': unsafe path or type'
  );
  const size = octal(124, 12);
  const end = 512 + Math.ceil(size / 512) * 512;
  check(
    size > 0 &&
      tar.length >= end + 1024 &&
      tar.length % 512 === 0 &&
      tar.subarray(512 + size).every((b) => !b),
    name + ': truncated or unexpected members'
  );
  const member = {
    path,
    type: 'file',
    mode: octal(100, 8).toString(8),
    size,
    mtime: octal(136, 12)
  };
  return { member, content: tar.subarray(512, 512 + size) };
}

function compare(label: string, actual: unknown, expected: unknown) {
  if (isDeepStrictEqual(actual, expected)) return;
  if (
    actual &&
    expected &&
    typeof actual === 'object' &&
    typeof expected === 'object'
  ) {
    for (const field of new Set([
      ...Object.keys(actual),
      ...Object.keys(expected)
    ])) {
      compare(
        label + '.' + field,
        Reflect.get(actual, field),
        Reflect.get(expected, field)
      );
    }
  }
  throw new Error('drift: ' + label + ' differs');
}

async function loadReleases() {
  const inventory: Record<string, unknown> = {};
  const binaries = new Map<string, Buffer>();
  for (const [tool, tag] of Object.entries(releases)) {
    for (const target of targets) {
      if (tool === 'gitignore-sync' && target.endsWith('msvc')) continue;
      const name = tool + '-' + target + '.tar.gz';
      const path = target.endsWith('msvc') ? tool + '.exe' : tool;
      const { member, content } = inspect(
        name,
        path,
        await archive(tool, tag, name)
      );
      inventory[name] = member;
      if (target === native) binaries.set(tool, content);
    }
  }
  compare('releases', Object.keys(pins).sort(), Object.keys(inventory).sort());
  return { inventory, binaries };
}

const config = {
  'forgemap.config.yaml':
    "root: '.'\ndefaultForge: github\nforges:\n  github:\n    type: github\n    host: github.com\n    dir: comGithub\n"
};
const stale = `local
# region gitignore-sync
# stacks: rust
# ─────────────────────────────────────────

# region rust@v1
/old-target
# endregion

# endregion
custom
`;

const requests = [
  {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: {
      protocolVersion: '2025-06-18',
      capabilities: {},
      clientInfo: { name: 'fixture', version: '1' }
    }
  },
  { jsonrpc: '2.0', method: 'notifications/initialized' },
  { jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} },
  { jsonrpc: '2.0', id: 3, method: 'fixture/invalid', params: {} }
];

function transcript(stdout: Buffer) {
  const text = bytes(stdout);
  check(
    typeof text === 'string' && text.endsWith('\n'),
    'malformed MCP stdout'
  );
  const lines = text.slice(0, -1).split('\n');
  const replies = lines.map((line) => JSON.parse(line));
  check(
    replies.length === 3 &&
      replies.every(
        (reply, i) => reply?.jsonrpc === '2.0' && reply.id === i + 1
      ) &&
      replies[0].result?.protocolVersion === '2025-06-18' &&
      Array.isArray(replies[1].result?.tools) &&
      replies[1].result.tools.length > 0 &&
      replies[2].error?.code === -32601,
    'malformed MCP replies'
  );
  return lines.map((line) => line + '\n');
}

type Case = {
  tool: keyof typeof releases;
  name: string;
  args: string[];
  files?: Record<string, string>;
  reject?: boolean;
};
const cases: Case[] = [
  { tool: 'forgemap', name: 'init', args: ['config', 'init'] },
  {
    tool: 'forgemap',
    name: 'exists',
    args: ['config', 'init'],
    files: config,
    reject: true
  },
  {
    tool: 'forgemap',
    name: 'mcp',
    args: ['mcp', '--config', 'forgemap.config.yaml'],
    files: config
  },
  { tool: 'bumpthis', name: 'mcp', args: ['mcp'] },
  { tool: 'bumpthis', name: 'next', args: ['next'] },
  { tool: 'bumpthis', name: 'bare', args: [] },
  {
    tool: 'bumpthis',
    name: 'invalid',
    args: ['next', '--invalid'],
    reject: true
  },
  {
    tool: 'gitignore-sync',
    name: 'version',
    args: ['-v']
  },
  {
    tool: 'gitignore-sync',
    name: 'verbose',
    args: ['--verbose', 'sync'],
    files: { '.gitignore': stale },
    reject: true
  },
  {
    tool: 'gitignore-sync',
    name: 'sync',
    args: ['sync'],
    files: { '.gitignore': stale }
  },
  {
    tool: 'gitignore-sync',
    name: 'unmanaged',
    args: ['sync'],
    files: { '.gitignore': 'local\n' },
    reject: true
  }
];

function bytes(buffer: Buffer) {
  const text = buffer.toString();
  return Buffer.from(text).equals(buffer)
    ? text
    : { base64: buffer.toString('base64') };
}

function snapshot(cwd: string) {
  const files = new Map<
    string,
    { mode: string; content: ReturnType<typeof bytes> }
  >();
  function visit(full: string, path: string) {
    const fd = openSync(
      full,
      constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK
    );
    try {
      const stat = fstatSync(fd);
      if (stat.isDirectory()) {
        // Keep descendants relative to the opened directory across renames.
        const dir = '/proc/self/fd/' + fd;
        for (const entry of readdirSync(dir)) {
          if (!path && entry === '.git') continue;
          visit(join(dir, entry), join(path, entry));
        }
      } else {
        check(path && stat.isFile(), 'unexpected file type: ' + path);
        files.set(path, {
          mode: (stat.mode & 0o7777).toString(8),
          content: bytes(readFileSync(fd))
        });
      }
    } finally {
      closeSync(fd);
    }
  }
  visit(cwd, '');
  return files;
}

function observe(test: Case, bin: string, dir: string) {
  const cwd = join(dir, 'repo');
  const home = join(dir, 'home');
  mkdirSync(cwd);
  mkdirSync(home);
  const env = {
    HOME: home,
    PATH: '/usr/bin:/bin',
    TMPDIR: dir,
    LC_ALL: 'C',
    TZ: 'UTC',
    NO_COLOR: '1',
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_CONFIG_GLOBAL: '/dev/null',
    GIT_TERMINAL_PROMPT: '0',
    GIT_AUTHOR_NAME: 'Fixture',
    GIT_COMMITTER_NAME: 'Fixture',
    GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
    GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
    GIT_AUTHOR_DATE: '2020-01-01T00:00:00Z',
    GIT_COMMITTER_DATE: '2020-01-01T00:00:00Z'
  };
  function run(program: string, args: string[], input = '') {
    const result = spawnSync(program, args, {
      cwd,
      env,
      input,
      timeout: 10000,
      killSignal: 'SIGKILL',
      maxBuffer: 1024 * 1024
    });
    if (result.error)
      throw new Error('infrastructure: ' + result.error.message);
    check(result.status !== null, 'signal ' + result.signal);
    return result;
  }
  function git(...args: string[]) {
    const result = run('git', args);
    check(result.status === 0, 'git: ' + result.stderr);
  }
  for (const [file, content] of Object.entries(test.files ?? {}))
    writeFileSync(join(cwd, file), content);
  git('init', '-q', '-b', 'main');
  git('add', '-f', '.');
  git('commit', '--allow-empty', '-qm', 'chore: base');
  git('tag', 'v1.2.3');
  git('commit', '--allow-empty', '-qm', 'feat: sample');
  const before = snapshot(cwd);
  const mcp = test.name === 'mcp';
  const stdin = mcp
    ? requests.map((request) => JSON.stringify(request) + '\n').join('')
    : '';
  const { status, stdout, stderr } = run(bin, test.args, stdin);
  check(
    test.reject ? status !== 0 : status === 0,
    'drift: unexpected status ' + status + ': ' + stderr
  );
  const after = snapshot(cwd);
  const changes = [];
  for (const path of [...new Set([...before.keys(), ...after.keys()])].sort()) {
    if (!isDeepStrictEqual(before.get(path), after.get(path)))
      changes.push({
        path,
        before: before.get(path) ?? null,
        after: after.get(path) ?? null
      });
  }
  function stream(buffer: Buffer) {
    const value = bytes(buffer);
    return test.tool === 'gitignore-sync' && typeof value === 'string'
      ? value.replaceAll(cwd + '/.gitignore', '<repo>/.gitignore')
      : value;
  }
  return {
    status,
    stdin,
    stdout: mcp ? transcript(stdout) : stream(stdout),
    stderr: stream(stderr),
    changes
  };
}

const [flag, stage, ...rest] = process.argv.slice(2);
check(
  flag === undefined || (flag === '--capture' && stage && !rest.length),
  'usage: check-fixtures.ts [--capture NEW_DIRECTORY]'
);
function verify(name: string, actual: unknown) {
  let expected;
  try {
    expected = JSON.parse(
      readFileSync(`fixtures/expected/${name}.json`, 'utf8')
    );
  } catch (error) {
    throw new Error(`invalid fixture input: ${name}: ${error}`);
  }
  compare(name, actual, expected);
}
check(
  process.platform === 'linux' && process.arch === 'x64',
  'infrastructure: replay requires x86_64 Linux'
);
const { inventory, binaries } = await loadReleases();
if (!stage) verify('archives', inventory);
console.log(Object.keys(inventory).length + ' archives');

process.umask(0o022);
const root = mkdtempSync(resolve(tmpdir(), 'zunder-'));
const results: Record<string, unknown> = {
  'gitignore-sync mcp': 'unsupported'
};
try {
  for (const [tool, content] of binaries) {
    const bin = join(root, tool);
    writeFileSync(bin, content, { mode: 0o700, flag: 'wx' });
  }
  for (const test of cases) {
    const label = test.tool + ' ' + test.name;
    const dir = mkdtempSync(join(root, 'case-'));
    try {
      results[label] = observe(test, join(root, test.tool), dir);
      console.log(label);
    } catch (error) {
      throw new Error(label + ': ' + String(error));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
if (stage) {
  mkdirSync(stage);
  for (const [name, value] of Object.entries({
    archives: inventory,
    cases: results
  })) {
    writeFileSync(
      join(stage, name + '.json'),
      JSON.stringify(value, null, 2) + '\n',
      { flag: 'wx' }
    );
  }
} else verify('cases', results);
