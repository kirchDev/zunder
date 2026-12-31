import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

type Package = {
  name: string;
  version: string;
  manifest_path: string;
  publish: string[] | null;
  features: Record<string, string[]>;
  dependencies: { name: string; path?: string; kind: string | null }[];
};

function packages(cwd: string, ...args: string[]): Package[] {
  const json = execFileSync(
    'cargo',
    ['metadata', '--format-version', '1', ...args],
    { cwd, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }
  );
  return JSON.parse(json).packages;
}

// Include optional and target-specific crates. The default build can miss them.
const workspace = packages(process.cwd(), '--locked', '--no-deps');
const candidates = new Map<string, Package>();
function include(name: string) {
  if (candidates.has(name)) return;
  const pkg = workspace.find((item) => item.name === name);
  assert(pkg, `Missing workspace package ${name}`);
  assert(
    pkg.publish === null || pkg.publish.includes('crates-io'),
    `${name} cannot be published to crates.io`
  );
  candidates.set(name, pkg);
  for (const dep of pkg.dependencies) {
    if (dep.path && dep.kind !== 'dev') include(dep.name);
  }
}
include('zunder');
include('zunder-mcp');

const root = realpathSync(mkdtempSync(join(tmpdir(), 'zunder-package-')));
try {
  const target = join(root, 'target');
  execFileSync(
    'cargo',
    [
      'package',
      '--locked',
      '--target-dir',
      target,
      ...[...candidates.keys()].flatMap((name) => ['-p', name])
    ],
    { stdio: 'inherit' }
  );

  // Use only Cargo's verified archive contents, never the source manifests.
  const demo = join(root, 'demo');
  mkdirSync(join(demo, 'src'), { recursive: true });
  const patches = [];
  for (const { name, version } of candidates.values()) {
    const dir = `${name}-${version}`;
    const archive = readFileSync(join(target, 'package', `${dir}.crate`));
    console.log(dir, createHash('sha256').update(archive).digest('hex'));
    patches.push(`${name} = { path = "../target/package/${dir}" }`);
  }
  const facade = candidates.get('zunder');
  const mcp = candidates.get('zunder-mcp');
  assert(facade && mcp);
  const features = Object.keys(facade.features).map((name) => `zunder/${name}`);
  copyFileSync(
    join(target, 'package', `zunder-${facade.version}`, 'examples', 'demo.rs'),
    join(demo, 'src', 'main.rs')
  );
  writeFileSync(
    join(demo, 'Cargo.toml'),
    `[package]
name = "demo"
version = "0.1.0"
edition = "2024"

[workspace]

[features]
full = ${JSON.stringify(features)}

[dependencies]
clap = { version = "4.6", features = ["derive"] }
zunder = "=${facade.version}"
zunder-mcp = "=${mcp.version}"

[dev-dependencies]
serde_json = "1"

[patch.crates-io]
${patches.join('\n')}
`
  );
  mkdirSync(join(demo, 'tests'));
  writeFileSync(
    join(demo, 'tests', 'mcp.rs'),
    `#[test]
fn ping() {
    let server = zunder_mcp::Server { name: "demo", version: "1", tools: &[] };
    let mut reply = Vec::new();
    server.serve(&br#"{"jsonrpc":"2.0","id":1,"method":"ping"}
"#[..], &mut reply).unwrap();
    let response: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(response, serde_json::json!({"jsonrpc":"2.0","id":1,"result":{}}));
}
`
  );
  const resolved = packages(demo, '--offline', '--all-features');
  for (const { name, version } of candidates.values()) {
    const paths = resolved
      .filter((pkg) => pkg.name === name)
      .map((pkg) => pkg.manifest_path);
    assert.deepEqual(paths, [
      join(target, 'package', `${name}-${version}`, 'Cargo.toml')
    ]);
  }
  execFileSync('cargo', ['test', '--frozen', '--test', 'mcp'], {
    cwd: demo,
    stdio: 'inherit'
  });
  for (const flags of [[], ['--all-features']]) {
    const output = execFileSync(
      'cargo',
      ['run', '--frozen', '--quiet', ...flags, '--', 'count', 'two words'],
      { cwd: demo, encoding: 'utf8' }
    );
    assert.equal(output, '2\n');
    console.log(
      `demo count 'two words' printed 2 and exited successfully (${flags[0] ?? 'default'})`
    );
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
