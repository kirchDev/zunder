import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { parse } from 'yaml';

test('tool Cargo updates group zunder before the minor and patch wildcard', () => {
  const template = readFileSync(
    'crates/zunder-cli/templates/dependabot.yml.in',
    'utf8'
  );
  const jobs = parse(template);
  const example = parse(
    readFileSync('examples/tool/.github/dependabot.yml', 'utf8')
  );
  assert.equal(jobs.length, 2);
  const [versions, security] = jobs;
  for (const job of [versions, example.updates[0]]) {
    assert.deepEqual(Object.keys(job.groups), ['zunder', 'cargo-minor-patch']);
  }
  assert.deepEqual(versions, {
    'package-ecosystem': 'cargo',
    directory: '/',
    'target-branch': 'dev',
    schedule: { interval: 'weekly' },
    cooldown: { 'default-days': 3 },
    labels: ['dependencies', 'stack: rust'],
    'commit-message': { prefix: 'fix(deps)' },
    groups: {
      zunder: { patterns: ['zunder*'] },
      'cargo-minor-patch': {
        patterns: ['*'],
        'update-types': ['minor', 'patch']
      }
    }
  });
  assert.deepEqual(example, {
    version: 2,
    updates: [
      versions,
      {
        ...security,
        'commit-message': { prefix: 'fix(deps)' },
        labels: ['dependencies', 'stack: rust']
      }
    ]
  });
  assert.deepEqual(security, {
    'package-ecosystem': 'cargo',
    directory: '/',
    schedule: { interval: 'weekly' },
    'open-pull-requests-limit': 0
  });
});
