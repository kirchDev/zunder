import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { isMap, isScalar, parseDocument } from 'yaml';

const workflowPath = 'kirchDev/bumpthis/.github/workflows/reusable-release.yml';

// Actions treats input names case-insensitively. Require one literal key at
// each step, without accepting aliases or merge keys as independent evidence.
function field(mapping: unknown, name: string) {
  if (!isMap(mapping)) throw new Error(`Missing mapping for ${name}`);
  for (const { key } of mapping.items) {
    if (
      !isScalar(key) ||
      typeof key.value !== 'string' ||
      key.value === '<<' ||
      (key.value.toLowerCase() === name && key.value !== name)
    ) {
      throw new Error(`Invalid or ambiguous key for ${name}`);
    }
  }
  return mapping.get(name, true);
}

function checkPin(workflow: string, proof: string) {
  const pair = /^(bumpthis-v\d+\.\d+\.\d+) ([0-9a-f]{40})\r?\n?$/.exec(proof);
  if (!pair) {
    throw new Error(
      'scripts/bumpthis.pin needs one bumpthis-vX.Y.Z and full commit SHA'
    );
  }
  const [, tag, sha] = pair;
  const doc = parseDocument(workflow);
  const problem = doc.errors[0] ?? doc.warnings[0];
  if (problem) {
    throw new Error(`Invalid or ambiguous YAML: ${problem.message}`);
  }
  const job = field(field(doc.contents, 'jobs'), 'release');
  const uses = field(job, 'uses');
  if (
    !isScalar(uses) ||
    !uses.range ||
    uses.value !== `${workflowPath}@${sha}`
  ) {
    throw new Error(`jobs.release.uses must be ${workflowPath}@${sha}`);
  }
  // Only a comment on the scalar's own line documents this pin.
  const [, valueEnd, nodeEnd] = uses.range;
  const tail = workflow.slice(valueEnd, nodeEnd).split(/\r?\n/, 1)[0];
  if (tail.trim() !== `# ${tag}`) {
    throw new Error(`jobs.release.uses needs the trailing comment # ${tag}`);
  }
  const input = field(field(job, 'with'), 'cli-tag');
  if (!isScalar(input) || input.value !== tag) {
    throw new Error(`jobs.release.with.cli-tag must be ${tag}`);
  }
}

test('the release workflow matches the reviewed bumpthis pin', () => {
  const file = '.github/workflows/release.yml';
  const proof = 'scripts/bumpthis.pin';
  try {
    checkPin(readFileSync(file, 'utf8'), readFileSync(proof, 'utf8'));
  } catch (error) {
    throw new Error(
      `${file}: ${error instanceof Error ? error.message : error}\n` +
        `Verify the upstream tag, then update ${proof}, jobs.release.uses, its trailing comment and with.cli-tag together. See docs/2.contributing/2.releases.md.`
    );
  }
});

const tag = 'bumpthis-v1.2.3';
const sha = 'b'.repeat(40);
const pin = `${tag} ${sha}\n`;
const workflow = `jobs:
  release:
    uses: kirchDev/bumpthis/.github/workflows/reusable-release.yml@${sha} # ${tag}
    with:
      cli-tag: ${tag}
`;

test('accepts a coordinated bump and ignores other jobs', () => {
  checkPin(workflow + '  other: { with: { cli-tag: another } }', pin);
});

test('rejects duplicate or malformed evidence even if it matches the stub', () => {
  assert.throws(() => checkPin(workflow, pin + pin), /bumpthis.pin/);
  assert.throws(() => checkPin(workflow, ''), /bumpthis.pin/);
  assert.throws(
    () => checkPin(workflow.replace(sha, 'abcd'), pin.replace(sha, 'abcd')),
    /bumpthis.pin/
  );
});

const missingInput = workflow.replace('cli-tag:', '# cli-tag:');
const cases = [
  ['wrong workflow', workflow.replace('reusable-release', 'other'), /uses/],
  ['SHA only', workflow.replace(sha, 'a'.repeat(40)), /uses/],
  ['comment only', workflow.replace(tag, 'other'), /comment/],
  ['detached comment', workflow.replace(' #', '\n    #'), /comment/],
  [
    'block scalar with detached comment',
    workflow.replace('uses: ', 'uses: |-\n      ').replace(' #', '\n    #'),
    /uses/
  ],
  [
    'stale CLI tag',
    workflow.replace(`cli-tag: ${tag}`, 'cli-tag: old'),
    /cli-tag/
  ],
  [
    'commented input with a matching sibling job',
    missingInput + `  other: { with: { cli-tag: ${tag} } }`,
    /cli-tag/
  ],
  ['duplicate input', workflow + '      cli-tag: another\n', /ambiguous/],
  ['conflicting spelling', workflow + '      CLI-TAG: another\n', /ambiguous/],
  ['multiple documents', workflow + '---\n' + workflow, /ambiguous/]
] as const;

for (const [name, copy, problem] of cases) {
  test(`rejects ${name}`, () => {
    assert.throws(() => checkPin(copy, pin), problem);
  });
}
