import assert from 'node:assert/strict';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  renameSync,
  readFileSync,
  rmSync,
  writeFileSync,
  existsSync
} from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';

const run = promisify(execFile);
const tools = [
  {
    title: 'gitignore-sync',
    changelog: 'CHANGELOG.md',
    install: [
      { label: 'npm', command: 'npm install -g @kirchdev/gitignore-sync' },
      { label: 'Homebrew', command: 'brew install kirchdev/tap/gitignore-sync' }
    ]
  },
  {
    title: 'bumpthis',
    changelog: 'crates/cli/CHANGELOG.md',
    tagComponent: 'bumpthis',
    install: [
      { label: 'Cargo', command: 'cargo install --locked bumpthis' },
      { label: 'npm', command: 'npm install -g bumpthis' }
    ],
    mcp: {
      name: 'bumpthis',
      executable: 'bumpthis',
      args: ['mcp'],
      clients: {
        claude: 'claude mcp add bumpthis -- bumpthis mcp',
        codex: 'codex mcp add bumpthis -- bumpthis mcp'
      }
    }
  }
];

// Both git ls-remote and Nuxt Content read this disposable repository over loopback.
async function serveGit(root) {
  const server = createServer((req, res) => {
    const advertise = req.url.endsWith('/info/refs?service=git-upload-pack');
    const git = spawn('git', [
      'upload-pack',
      '--stateless-rpc',
      ...(advertise ? ['--advertise-refs'] : []),
      root
    ]);
    res.setHeader(
      'content-type',
      'application/x-git-upload-pack-' +
        (advertise ? 'advertisement' : 'result')
    );
    if (advertise) res.write('001e# service=git-upload-pack\n0000');
    req.pipe(git.stdin);
    git.stdout.pipe(res);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return server;
}

function populate(root, tool) {
  const git = (...args) =>
    execFileSync(
      'git',
      [
        '-c',
        'user.name=Fixture',
        '-c',
        'user.email=fixture@example.org',
        ...args
      ],
      { cwd: root }
    );
  const put = (file, text) => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), text);
  };
  git('init', '-q', '-b', 'main');
  for (const edition of ['0.1.0', '1.0.0', '2.0.0', 'main']) {
    const marker = `${tool.title} edition ${edition}`;
    put('docs/index.md', `# ${tool.title}\n\n[Read the guide](/guide/start)\n`);
    put(
      'docs/guide/start.md',
      `# Guide\n\n${marker}\n\n[Previous guide](/legacy-${tool.title})\n`
    );
    put('docs/guide/next.md', '# Next steps\n\nRead the release notes.\n');
    put(
      `docs/legacy-${tool.title}.md`,
      `# Previous guide\n\nKept for ${tool.title}.\n`
    );
    put(
      tool.changelog,
      `## 2.0.0 (2026-01-01)\n\n- Release notes for ${marker}.\n`
    );
    put(
      'setup.json',
      JSON.stringify({
        install: tool.install,
        mcp: edition === '1.0.0' ? undefined : tool.mcp
      })
    );
    git('add', 'docs', 'setup.json', tool.changelog);
    git('commit', '-qm', edition);
    if (edition !== 'main')
      git(
        'tag',
        (tool.tagComponent ? tool.tagComponent + '-' : '') + 'v' + edition
      );
  }
  if (tool.tagComponent) git('tag', 'another-v9.0.0');
}

async function build(root, tool, releases) {
  const site = join(root, '.zunder/site');
  const server = await serveGit(root);
  const repo = `http://127.0.0.1:${server.address().port}/tools/${tool.title}.git`;
  const source = releases && {
    repo,
    releases,
    tagComponent: tool.tagComponent,
    refs: [{ branch: 'main', status: 'upcoming' }]
  };
  writeFileSync(
    join(root, 'site.json'),
    JSON.stringify({
      title: tool.title,
      url: `https://${tool.title}.example`,
      changelog: tool.changelog,
      source
    })
  );
  try {
    await run('pnpm', ['install', '--offline', '--frozen-lockfile'], {
      cwd: site
    });
    await run('pnpm', ['run', 'generate'], { cwd: site });
    return join(site, '.output/public');
  } finally {
    server.close();
  }
}

async function checkTabs(page, path, methods) {
  await page.goto(path, { waitUntil: 'networkidle' });
  const group = page.locator('[data-duxt-tabs]');
  assert.deepEqual(
    await group
      .getByRole('tab')
      .allTextContents()
      .then((labels) => labels.map((x) => x.trim())),
    methods.map((m) => m.label)
  );
  for (const { label, command } of methods) {
    await group.getByRole('tab', { name: label, exact: true }).click();
    const code = group.locator(
      '[data-duxt-tab-panel][data-duxt-selected] code'
    );
    assert.equal((await code.textContent()).replace(/\n$/, ''), command);
    await group.getByRole('button', { name: /Copy code|Copied/ }).click();
    assert.equal(await page.evaluate(() => window.copied), command);
  }
}

async function checkSite(root, output, tool, versioned) {
  const read = (path) => readFileSync(join(output, path), 'utf8');
  const { chromium } = createRequire(
    realpathSync(
      join(root, '.zunder/site/node_modules/@kirchdev/duxt/package.json')
    )
  )('playwright-core');
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH
  });
  try {
    const page = await browser.newPage({ baseURL: 'https://fixture.example' });
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.route('**/*', (route) => {
      const url = new URL(route.request().url());
      if (url.hostname !== 'fixture.example') return route.abort();
      const path = join(output, url.pathname);
      const file = existsSync(join(path, 'index.html'))
        ? join(path, 'index.html')
        : path;
      if (!existsSync(file)) return route.fulfill({ status: 404 });
      return route.fulfill({ path: file });
    });
    await page.addInitScript(() =>
      Object.defineProperty(navigator, 'clipboard', {
        value: {
          writeText(text) {
            window.copied = text;
          }
        }
      })
    );
    await checkTabs(page, '/install', tool.install);
    const other = tools.find((t) => t.title !== tool.title);
    for (const file of [
      'llms.txt',
      'llms-full.txt',
      'install/index.html',
      'releases/index.html',
      'releases/v2.0.0/index.html'
    ]) {
      assert.ok(
        !read(file).includes(other.title),
        file + ' contains ' + other.title
      );
    }
    assert.equal(existsSync(join(output, 'install/mcp.md')), Boolean(tool.mcp));
    if (tool.mcp) {
      const { claude, codex } = tool.mcp.clients;
      assert.ok(
        read('llms.txt').includes(
          `https://${tool.title}.example/install/mcp.md`
        )
      );
      for (const command of [claude, codex])
        assert.ok(read('install/mcp.md').includes(command));
      await checkTabs(page, '/install/mcp', [
        { label: 'Claude Code', command: claude },
        { label: 'Codex', command: codex }
      ]);
    }
    await page.goto('/guide/start', { waitUntil: 'networkidle' });
    const edition = versioned ? '2.0.0' : 'main';
    await page
      .getByText(`${tool.title} edition ${edition}`, { exact: true })
      .first()
      .waitFor();
    if (versioned) {
      assert.ok(!existsSync(join(output, '1.x/install/mcp.md')));
      assert.ok(!existsSync(join(output, '0.1.x/index.html')));
      assert.ok(!existsSync(join(output, '9.x/index.html')));
      for (const prefix of ['1.x', 'main']) {
        for (const method of tool.install)
          assert.ok(read(prefix + '/install.md').includes(method.command));
      }
      for (const [label, path, edition] of [
        ['1.x', '/1.x/guide/start', '1.0.0'],
        ['main', '/main/guide/start', 'main'],
        ['2.x', '/guide/start', '2.0.0']
      ]) {
        await page.locator('[data-duxt-version-trigger]:visible').click();
        const choices = page.getByRole('menuitem');
        await choices.first().waitFor();
        assert.deepEqual((await choices.allTextContents()).sort(), [
          '1.x',
          '2.xdefault',
          'mainupcoming'
        ]);
        await choices.filter({ hasText: label }).click();
        await page.waitForURL('https://fixture.example' + path);
        await page
          .getByText(`${tool.title} edition ${edition}`, { exact: true })
          .first()
          .waitFor();
      }
    }
    await page
      .getByRole('link', { name: 'Previous guide', exact: true })
      .first()
      .click();
    await page
      .getByText('Kept for ' + tool.title + '.', { exact: true })
      .first()
      .waitFor();
    assert.deepEqual(errors, []);
    assert.ok(read('releases/index.html').includes('href="/releases/v2.0.0"'));
    assert.ok(
      read('releases/v2.0.0.md').includes(
        `Release notes for ${tool.title} edition ${versioned ? '2.0.0' : 'main'}`
      )
    );
  } finally {
    await browser.close();
  }
}

function project(dir, tool) {
  const root = join(dir, tool.title);
  execFileSync(resolve('target/debug/zunder'), ['new', root]);
  populate(root, tool);
  return root;
}

test('the site preset can package and install a local node-pre-gyp archive', async (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'site-archive-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = join(dir, 'tool');
  execFileSync(resolve('target/debug/zunder'), ['new', root]);
  const site = join(root, '.zunder/site');
  await run('pnpm', ['install', '--offline', '--frozen-lockfile'], {
    cwd: site
  });

  // Nuxt's file tracer only looks up bindings. A site build alone misses
  // broken tar callbacks in the package and install commands.
  let cli = join(site, 'package.json');
  for (const dependency of [
    'nuxt/package.json',
    '@nuxt/nitro-server/package.json',
    'nitropack/package.json',
    '@vercel/nft',
    '@mapbox/node-pre-gyp/bin/node-pre-gyp'
  ]) {
    cli = createRequire(cli).resolve(dependency);
  }
  writeFileSync(
    join(dir, 'package.json'),
    JSON.stringify({
      name: 'probe',
      version: '0.0.1',
      main: 'index.js',
      binary: {
        module_name: 'probe',
        module_path: 'lib',
        host: 'file://./build/stage/'
      }
    })
  );
  const file = join(dir, 'lib/probe.node');
  mkdirSync(join(dir, 'lib'));
  writeFileSync(file, 'fixture');
  await run(process.execPath, [cli, 'package'], { cwd: dir });
  rmSync(file);
  await run(process.execPath, [cli, 'install'], { cwd: dir });
  assert.equal(readFileSync(file, 'utf8'), 'fixture');
});

test('published CLI documentation', async (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'sites-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const releases of [undefined, { select: 'line', min: 'v1.0.0' }]) {
    const batch = mkdtempSync(join(dir, 'build-'));
    const builds = tools.map(async (tool) => {
      const root = project(batch, tool);
      const output = await build(root, tool, releases);
      await checkSite(root, output, tool, Boolean(releases));
      console.log(
        tool.title,
        releases ? 'release editions' : 'checkout',
        'verified'
      );
      return output;
    });
    const results = await Promise.allSettled(builds);
    for (const result of results)
      if (result.status === 'rejected') throw result.reason;
    if (releases) {
      const last = join(results[0].value, 'index.html');
      const before = readFileSync(last);
      const failed = mkdtempSync(join(dir, 'failed-'));
      try {
        const root = project(failed, tools[0]);
        await assert.rejects(
          build(root, tools[0], { select: 'line', min: 'v99.0.0' }),
          (error) => {
            assert.match(
              error.stderr + error.stdout,
              /releases selection "line" on .*gitignore-sync\.git found no SemVer tags to publish at or above releases.min "v99.0.0"/
            );
            return true;
          }
        );
        const site = join(root, '.zunder/site');
        const generate = () => run('pnpm', ['run', 'generate'], { cwd: site });
        writeFileSync(
          join(root, 'site.json'),
          JSON.stringify({
            title: tools[0].title,
            changelog: tools[0].changelog
          })
        );
        writeFileSync(
          join(root, 'setup.json'),
          JSON.stringify({
            install: tools[0].install,
            mcp: { ...tools[1].mcp, clients: { codex: 'bumpthis mcp' } }
          })
        );
        await assert.rejects(
          generate(),
          /Unverified MCP registration for codex/
        );

        // Simulate an unsupported installation without writing through pnpm's links.
        const layer = join(site, 'node_modules/@kirchdev/duxt');
        renameSync(layer, layer + '-locked');
        mkdirSync(layer);
        writeFileSync(join(layer, 'package.json'), '{"version":"0.25.0"}');
        await assert.rejects(generate(), /Unsupported duxt 0\.25\.0.*0\.28\.0/);
      } finally {
        rmSync(failed, { recursive: true, force: true });
      }
      assert.deepEqual(readFileSync(last), before);
    }
  }
});
