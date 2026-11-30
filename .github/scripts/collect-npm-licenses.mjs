import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [ui, out, wailsVersion, wailsLicense] = process.argv.slice(2);
const lock = JSON.parse(readFileSync(join(ui, 'package-lock.json'), 'utf8'));
const allowed = new Set(['0BSD', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'MIT', 'OFL-1.1']);
const inventory = [];

for (const [path, entry] of Object.entries(lock.packages)) {
  if (!path || entry.dev) continue;
  if (!allowed.has(entry.license)) {
    throw new Error(`Review the license for ${path}: ${entry.license ?? 'missing'}`);
  }

  const directory = join(ui, path);
  const installed = existsSync(join(directory, 'package.json'));
  inventory.push({ path, version: entry.version, spdx: entry.license, installed });
  if (!installed && entry.optional) continue;

  const files = readdirSync(directory, { withFileTypes: true })
    .filter((file) => file.isFile() && /^(licen[cs]e|copying|ofl|notice)([._-].*)?$/i.test(file.name));
  const destination = join(out, path);
  mkdirSync(destination, { recursive: true });
  if (files.length === 0 && path === 'node_modules/@wailsio/runtime'
      && `v${entry.version}` === wailsVersion) {
    copyFileSync(wailsLicense, join(destination, 'LICENSE'));
    continue;
  }
  if (!files.some((file) => !/^notice/i.test(file.name))) {
    throw new Error(`License text missing for ${path}@${entry.version}`);
  }
  for (const file of files) {
    copyFileSync(join(directory, file.name), join(destination, file.name));
  }
}

writeFileSync(join(out, 'inventory.json'), JSON.stringify(inventory, null, 2) + '\n');
