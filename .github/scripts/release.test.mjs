// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

/**
 * What the release workflow decides, checked before a tag is pushed: nothing else runs it until it
 * publishes. The steps are read from release.yml and run as they are written there.
 *
 *   node --test .github/scripts/release.test.mjs
 */
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, delimiter, dirname, join } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = dirname(dirname(dirname(fileURLToPath(import.meta.url))));
const workflow = readFileSync(join(root, '.github', 'workflows', 'release.yml'), 'utf8');
const scratch = mkdtempSync(join(tmpdir(), 'atlas-release-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

/** The lines of a step, from its name to the next step. */
function step(name) {
  const lines = workflow.split('\n');
  const start = lines.indexOf(`      - name: ${name}`);
  assert.notEqual(start, -1, `no step named "${name}" in release.yml`);
  const end = lines.findIndex((line, index) => index > start && /^ {0,6}\S/.test(line));
  return lines.slice(start, end === -1 ? lines.length : end);
}

/** The script of a step, as the runner would get it. */
function script(name) {
  const lines = step(name);
  return lines
    .slice(lines.indexOf('        run: |') + 1)
    .map((line) => line.slice(10))
    .join('\n');
}

/** Runs a step with only the variables given, plus the path: those of this machine decide nothing. */
function runStep(name, cwd, env) {
  return spawnSync('bash', ['-c', script(name)], {
    cwd,
    env: { PATH: process.env.PATH, ...env },
    encoding: 'utf8',
  });
}

function releaseChannel(tag) {
  return spawnSync(join(root, '.github', 'scripts', 'release-channel.sh'), [tag], { encoding: 'utf8' });
}

test('a vX.Y.Z tag is stable, a vX.Y.Z-beta.N tag is a beta', () => {
  for (const [tag, channel] of [
    ['v1.2.0', 'stable'],
    ['v10.20.30', 'stable'],
    ['v1.2.0-beta.1', 'beta'],
    ['v1.2.0-beta.10', 'beta'],
  ]) {
    const { status, stdout } = releaseChannel(tag);
    assert.deepEqual([status, stdout.trim()], [0, channel], tag);
  }
});

test('any other tag shape publishes on no channel', () => {
  const refused = [
    'v1.2.0-beta-3',
    'v1.2.0-beta',
    'v1.2.0-beta.',
    'v1.2.0-beta.1.2',
    'v1.2.0-beta.1x',
    'v1.2.0-Beta.1',
    'v1.2.0-rc.1',
    'v1.2.0+1',
    'v1.2',
    'v1.2.0.1',
    '1.2.0',
    'xv1.2.0',
    'v1.2.0\nv1.2.0',
    'beta-feed',
    '',
  ];
  for (const tag of refused) {
    const { status, stdout } = releaseChannel(tag);
    assert.notEqual(status, 0, JSON.stringify(tag));
    assert.equal(stdout, '', JSON.stringify(tag));
  }
});

test('the verify job takes the channel from the script and stops when it refuses the tag', () => {
  const output = join(scratch, 'verify-output');
  writeFileSync(output, '');
  const { status, stderr } = runStep('Resolve the channel and check the version', root, {
    TAG: 'v1.2.0-rc.1',
    GITHUB_OUTPUT: output,
  });
  assert.notEqual(status, 0);
  assert.match(stderr, /unsupported release tag/);
  assert.equal(readFileSync(output, 'utf8'), '');
});

/** What the build job hands to the next steps for a channel and the secrets a repository holds. */
function composeConfig(channel, { signingKey = '', pubkey = '' } = {}) {
  const envFile = join(scratch, 'github-env');
  writeFileSync(envFile, '');
  const { status } = runStep('Compose the configuration of the channel', root, {
    CHANNEL: channel,
    SIGNING_KEY: signingKey,
    PUBKEY: pubkey,
    GITHUB_ENV: envFile,
    GITHUB_SERVER_URL: 'https://github.com',
    GITHUB_REPOSITORY: 'owner/atlas',
  });
  const env = Object.fromEntries(
    readFileSync(envFile, 'utf8')
      .split('\n')
      .filter(Boolean)
      .map((line) => [line.slice(0, line.indexOf('=')), line.slice(line.indexOf('=') + 1)]),
  );
  return { status, channel: env.ATLAS_CHANNEL, config: env.CHANNEL_CONFIG && JSON.parse(env.CHANNEL_CONFIG) };
}

const overlay = JSON.parse(readFileSync(join(root, 'crates', 'atlas-desktop', 'tauri.beta.conf.json'), 'utf8'));
const keys = { signingKey: 'secret', pubkey: 'public' };

test('a signed stable build merges nothing but the stable feed', () => {
  assert.deepEqual(composeConfig('stable', keys), {
    status: 0,
    channel: undefined,
    config: {
      bundle: { createUpdaterArtifacts: true },
      plugins: {
        updater: {
          endpoints: ['https://github.com/owner/atlas/releases/latest/download/latest.json'],
          pubkey: 'public',
        },
      },
    },
  });
});

test('a signed beta build merges its overlay and a feed releases/latest never names', () => {
  assert.deepEqual(composeConfig('beta', keys), {
    status: 0,
    channel: 'beta',
    config: {
      ...overlay,
      bundle: { ...overlay.bundle, createUpdaterArtifacts: true },
      plugins: {
        updater: {
          endpoints: ['https://raw.githubusercontent.com/owner/atlas/beta-feed/latest-beta.json'],
          pubkey: 'public',
        },
      },
    },
  });
});

test('without the signing key neither channel looks for updates', () => {
  assert.deepEqual(composeConfig('stable'), { status: 0, channel: undefined, config: undefined });
  assert.deepEqual(composeConfig('beta'), { status: 0, channel: 'beta', config: overlay });
});

test('half of the signing setup fails the build on both channels', () => {
  for (const channel of ['stable', 'beta']) {
    for (const half of [{ signingKey: 'secret' }, { pubkey: 'public' }]) {
      const { status, config } = composeConfig(channel, half);
      assert.notEqual(status, 0, channel);
      assert.equal(config, undefined, channel);
    }
  }
});

/** The artifacts of the six build jobs, named as the bundler names them after `product`. */
function fakeRelease(channel, product, version, { isSigned = true } = {}) {
  const folder = mkdtempSync(join(scratch, `${channel}-`));
  cpSync(join(root, '.github'), join(folder, '.github'), { recursive: true });
  for (const arch of ['aarch64', 'x86_64']) {
    const bundles = {
      macos: [`dmg/${product}_${version}_${arch}.dmg`, `macos/${product}_${version}_${arch}.app.tar.gz`],
      windows: [`nsis/${product}_${version}_${arch}-setup.exe`],
      linux: [`appimage/${product}_${version}_${arch}.AppImage`, `deb/${product}_${version}_${arch}.deb`],
    };
    for (const [os, files] of Object.entries(bundles)) {
      for (const file of files) {
        const path = join(folder, 'artifacts', `bundle-${os}-${arch}`, file);
        mkdirSync(dirname(path), { recursive: true });
        writeFileSync(path, 'bundle');
        if (isSigned && !file.endsWith('.dmg')) writeFileSync(`${path}.sig`, `signature of ${os} ${arch}`);
      }
    }
  }
  return folder;
}

function fileNames(folder) {
  return readdirSync(join(folder, 'artifacts'), { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => entry.name);
}

/** The release job up to the upload: what it publishes, and the manifest it names. */
function composeRelease(folder, channel, version) {
  const output = join(folder, 'github-output');
  writeFileSync(output, '');
  const { status, stderr } = runStep('Compose the update manifest', folder, {
    CHANNEL: channel,
    VERSION: version,
    TAG: `v${version}`,
    GITHUB_OUTPUT: output,
    GITHUB_REPOSITORY: 'owner/atlas',
  });
  assert.equal(status, 0, stderr);
  const written = readFileSync(output, 'utf8');
  return {
    manifest: written.match(/^manifest=(.*)$/m)?.[1],
    files: written.split('RELEASE_FILES_EOF')[1].trim().split('\n'),
  };
}

test('a stable release publishes latest.json and no beta manifest', () => {
  const folder = fakeRelease('stable', 'Atlas', '1.2.0');
  const { manifest, files } = composeRelease(folder, 'stable', '1.2.0');
  assert.equal(manifest, 'artifacts/latest.json');
  assert.deepEqual(files.filter((file) => file.endsWith('.json')), ['artifacts/latest.json']);
  assert.deepEqual(fileNames(folder).filter((name) => name.endsWith('.json')), ['latest.json']);
});

test('the URLs of the beta manifest name the renamed assets, which GitHub keeps as they are', () => {
  const version = '1.2.0-beta.1';
  const folder = fakeRelease('beta', 'Atlas (Beta)', version);
  const renamed = runStep('Give the beta bundles names GitHub keeps', folder, {});
  assert.equal(renamed.status, 0, renamed.stderr);
  const names = fileNames(folder);
  // Letters, digits, dots, dashes and underscores are what GitHub leaves untouched.
  for (const name of names) assert.match(name, /^Atlas-Beta_[\w.-]+$/);
  assert.equal(names.filter((name) => name.endsWith('.sig')).length, 8);

  const { manifest, files } = composeRelease(folder, 'beta', version);
  assert.equal(manifest, 'artifacts/latest-beta.json');
  assert.deepEqual(files.filter((file) => file.endsWith('.json')), ['artifacts/latest-beta.json']);
  assert.ok(!fileNames(folder).includes('latest.json'));
  const { platforms } = JSON.parse(readFileSync(join(folder, manifest), 'utf8'));
  assert.equal(Object.keys(platforms).length, 14);
  for (const { url } of Object.values(platforms)) {
    assert.equal(dirname(url), `https://github.com/owner/atlas/releases/download/v${version}`);
    assert.ok(names.includes(basename(url)) && names.includes(`${basename(url)}.sig`), url);
  }
});

test('an unsigned release names no manifest, so no feed is published', () => {
  for (const [channel, product, version] of [
    ['stable', 'Atlas', '1.2.0'],
    ['beta', 'Atlas-Beta', '1.2.0-beta.1'],
  ]) {
    const { manifest, files } = composeRelease(
      fakeRelease(channel, product, version, { isSigned: false }),
      channel,
      version,
    );
    assert.equal(manifest, undefined);
    assert.ok(!files.some((file) => file.endsWith('.json')), channel);
  }
});

test('only a beta is a prerelease, kept away from the latest release', () => {
  assert.ok(workflow.includes("\n          prerelease: ${{ needs.verify.outputs.channel == 'beta' }}\n"));
  assert.ok(
    workflow.includes("\n          make_latest: ${{ needs.verify.outputs.channel == 'beta' && 'false' || '' }}\n"),
  );
});

/** Runs the publish step of `channel` against a `gh` that records its calls. */
function publishRelease(channel) {
  const bin = mkdtempSync(join(scratch, 'bin-'));
  const log = join(bin, 'calls');
  writeFileSync(log, '');
  const gh = join(bin, 'gh');
  writeFileSync(gh, `#!/bin/sh\necho "$@" >> "${log}"\n`);
  chmodSync(gh, 0o755);
  const { status, stderr } = spawnSync('bash', ['-c', script('Publish the release')], {
    env: { PATH: `${bin}${delimiter}${process.env.PATH}`, TAG: 'v1.2.0', CHANNEL: channel },
    encoding: 'utf8',
  });
  assert.equal(status, 0, stderr);
  return readFileSync(log, 'utf8').trim().split('\n');
}

test('the release is drafted with its assets, then published, a beta still as a prerelease', () => {
  assert.ok(workflow.includes('\n          draft: true\n'));
  assert.deepEqual(publishRelease('stable'), ['release edit v1.2.0 --draft=false']);
  assert.deepEqual(publishRelease('beta'), ['release edit v1.2.0 --draft=false --prerelease --latest=false']);
});

test('only a signed beta release touches the beta feed', () => {
  for (const name of ['Give the beta bundles names GitHub keeps', 'Publish the update feed of the beta']) {
    assert.match(step(name)[1], /if: needs\.verify\.outputs\.channel == 'beta'/, name);
  }
  assert.match(step('Publish the update feed of the beta')[1], /&& steps\.manifest\.outputs\.manifest != ''$/);
});

function git(cwd, ...args) {
  const { status, stdout, stderr } = spawnSync('git', args, { cwd, encoding: 'utf8' });
  assert.equal(status, 0, `git ${args.join(' ')}: ${stderr}`);
  return stdout.trim();
}

/**
 * Runs the feed step to publish `version` from a clone whose origin is a bare repository. Its
 * branch beta-feed may be missing or name the beta `published`; `origin` may be unreadable.
 */
function publishFeed({ published, version = '1.2.0-beta.2', isReadable = true } = {}) {
  const folder = mkdtempSync(join(scratch, 'feed-'));
  const origin = join(folder, 'origin.git');
  const clone = join(folder, 'clone');
  git(folder, 'init', '--quiet', '--bare', origin);
  git(folder, 'init', '--quiet', clone);
  git(clone, 'remote', 'add', 'origin', isReadable ? origin : join(folder, 'missing.git'));
  if (published) {
    const seed = join(folder, 'seed');
    git(folder, 'init', '--quiet', '--initial-branch', 'beta-feed', seed);
    writeFileSync(join(seed, 'latest-beta.json'), JSON.stringify({ version: published }));
    git(seed, 'add', '.');
    git(seed, '-c', 'user.name=seed', '-c', 'user.email=seed@example.com', 'commit', '--quiet', '-m', 'seed');
    git(seed, 'push', '--quiet', origin, 'beta-feed');
  }
  mkdirSync(join(clone, 'artifacts'));
  writeFileSync(join(clone, 'artifacts', 'latest-beta.json'), JSON.stringify({ version }));
  const { status, stderr } = runStep('Publish the update feed of the beta', clone, {
    MANIFEST: 'artifacts/latest-beta.json',
    VERSION: version,
    HOME: folder,
  });
  const read = (args) => spawnSync('git', args, { cwd: origin, encoding: 'utf8' });
  const feed = read(['show', 'beta-feed:latest-beta.json']);
  const count = read(['rev-list', '--count', 'beta-feed']);
  return {
    status,
    stderr,
    feed: feed.status === 0 ? JSON.parse(feed.stdout).version : undefined,
    commits: count.status === 0 ? Number(count.stdout) : 0,
    files: read(['ls-tree', '--name-only', 'beta-feed']).stdout.trim().split('\n'),
  };
}

test('the first beta creates the branch of the feed with the manifest alone', () => {
  const { status, stderr, feed, commits, files } = publishFeed();
  assert.equal(status, 0, stderr);
  assert.equal(feed, '1.2.0-beta.2');
  assert.equal(commits, 1);
  assert.deepEqual(files, ['latest-beta.json']);
});

test('a later beta commits its manifest on top of the feed', () => {
  for (const [published, version] of [
    ['1.2.0-beta.1', '1.2.0-beta.2'],
    ['1.2.0-beta.9', '1.2.0-beta.10'],
    ['1.2.9-beta.5', '1.10.0-beta.1'],
    // Run again: the rebuilt bundles carry new signatures.
    ['1.2.0-beta.2', '1.2.0-beta.2'],
  ]) {
    const { status, stderr, feed, commits } = publishFeed({ published, version });
    assert.equal(status, 0, stderr);
    assert.deepEqual([feed, commits], [version, 2], `${published} then ${version}`);
  }
});

test('a beta older than the one the feed names leaves the feed as it is', () => {
  for (const [published, version] of [
    ['1.2.0-beta.2', '1.2.0-beta.1'],
    ['1.2.0-beta.10', '1.2.0-beta.9'],
    ['1.3.0-beta.1', '1.2.0-beta.7'],
    ['2.0.0-beta.1', '1.9.9-beta.3'],
  ]) {
    const { status, stderr, feed, commits } = publishFeed({ published, version });
    assert.equal(status, 0, stderr);
    assert.deepEqual([feed, commits], [published, 1], `${published} then ${version}`);
  }
});

test('a feed that cannot be read is not overwritten', () => {
  const { status, feed } = publishFeed({ isReadable: false });
  assert.notEqual(status, 0);
  assert.equal(feed, undefined);
});
