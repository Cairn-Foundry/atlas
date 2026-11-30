// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

/**
 * Composes the manifest the updater of the shell reads (latest.json, latest-beta.json for the beta)
 * from the bundles the build jobs uploaded. Run from the root of the repository:
 *
 *   node .github/scripts/build-updater-manifest.mjs <version> <tag> <artifacts-dir> <out-file>
 *
 * Every platform below must resolve to exactly one bundle and its signature, or the script fails:
 * a release that misses one would leave those installations without an update.
 *
 * The manifest carries no release notes: what changed is told on the page of the release, which
 * the application links to.
 */
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';

/** Each bundle the updater installs, and the keys it is looked up under (`{os}-{arch}[-{installer}]`). */
const PLATFORMS = [
  { dir: 'bundle-macos-aarch64', pattern: /\.app\.tar\.gz$/, keys: ['darwin-aarch64', 'darwin-aarch64-app'] },
  { dir: 'bundle-macos-x86_64', pattern: /\.app\.tar\.gz$/, keys: ['darwin-x86_64', 'darwin-x86_64-app'] },
  { dir: 'bundle-windows-x86_64', pattern: /-setup\.exe$/, keys: ['windows-x86_64', 'windows-x86_64-nsis'] },
  { dir: 'bundle-windows-aarch64', pattern: /-setup\.exe$/, keys: ['windows-aarch64', 'windows-aarch64-nsis'] },
  // An AppImage replaces itself; a deb is installed again through dpkg, so each gets its own bundle.
  { dir: 'bundle-linux-x86_64', pattern: /\.AppImage$/, keys: ['linux-x86_64', 'linux-x86_64-appimage'] },
  { dir: 'bundle-linux-x86_64', pattern: /\.deb$/, keys: ['linux-x86_64-deb'] },
  { dir: 'bundle-linux-aarch64', pattern: /\.AppImage$/, keys: ['linux-aarch64', 'linux-aarch64-appimage'] },
  { dir: 'bundle-linux-aarch64', pattern: /\.deb$/, keys: ['linux-aarch64-deb'] },
];

function fail(message) {
  console.error(`build-updater-manifest: ${message}`);
  process.exit(1);
}

function listFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) files.push(...listFiles(path));
    else files.push(path);
  }
  return files;
}

const [version, tag, artifactsDir, outFile] = process.argv.slice(2);
if (!version || !tag || !artifactsDir || !outFile) {
  fail('usage: build-updater-manifest.mjs <version> <tag> <artifacts-dir> <out-file>');
}
const repository = process.env.GITHUB_REPOSITORY;
if (!repository) fail('GITHUB_REPOSITORY is not set');
const server = process.env.GITHUB_SERVER_URL || 'https://github.com';

const platforms = {};
for (const { dir, pattern, keys } of PLATFORMS) {
  let files;
  try {
    files = listFiles(join(artifactsDir, dir));
  } catch {
    fail(`missing artifact directory ${dir}`);
  }
  const bundles = files.filter((file) => pattern.test(file));
  if (bundles.length !== 1) fail(`expected one bundle matching ${pattern} in ${dir}, found ${bundles.length}`);
  const [bundle] = bundles;
  if (!files.includes(`${bundle}.sig`)) fail(`missing signature for ${basename(bundle)} in ${dir}`);
  const signature = readFileSync(`${bundle}.sig`, 'utf-8').trim();
  if (!signature) fail(`empty signature for ${basename(bundle)}`);

  // GitHub turns every space of an uploaded asset's name into a dot: the URL names the asset, not the file.
  const asset = basename(bundle).replace(/ /g, '.');
  const url = `${server}/${repository}/releases/download/${tag}/${encodeURIComponent(asset)}`;
  for (const key of keys) platforms[key] = { signature, url };
}

const manifest = {
  version,
  pub_date: new Date().toISOString(),
  releasePage: `${server}/${repository}/releases/tag/${encodeURIComponent(tag)}`,
  platforms,
};
writeFileSync(outFile, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`build-updater-manifest: ${Object.keys(platforms).length} platform keys written to ${outFile}`);
