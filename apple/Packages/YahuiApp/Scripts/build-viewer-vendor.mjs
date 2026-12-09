#!/usr/bin/env node
// Builds the file viewer's CodeMirror 6 bundle, reproducibly:
//   Sources/ChatHost/Resources/Viewer/vendor/codemirror.min.js   (one IIFE defining window.CM)
//   Sources/ChatHost/Resources/Viewer/vendor/codemirror.LICENSE.md (every bundled package, its version and licence)
// from the exact versions pinned in Tools/viewer-vendor (package.json + package-lock.json; `npm ci`).
// The tool directory is a build tool, not a dependency of the app; its node_modules is not committed.
//
//   node apple/Packages/YahuiApp/Scripts/build-viewer-vendor.mjs           build and write
//   node apple/Packages/YahuiApp/Scripts/build-viewer-vendor.mjs --check   build, compare with the committed files
//   add --clean to remove Tools/viewer-vendor/node_modules afterwards (by its literal path
//   apple/Packages/YahuiApp/Tools/viewer-vendor/node_modules from the checked repository root)
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const app = resolve(here, '..');
const tool = join(app, 'Tools', 'viewer-vendor');
const out = join(app, 'Sources', 'ChatHost', 'Resources', 'Viewer', 'vendor');
const check = process.argv.includes('--check');

if (!existsSync(join(tool, 'node_modules', 'esbuild'))) {
  execFileSync('npm', ['ci', '--no-audit', '--no-fund'], { cwd: tool, stdio: 'inherit' });
}
const require = createRequire(join(tool, 'package.json'));
const esbuild = require('esbuild');

const BANNER = '/* CodeMirror 6 and the packages it bundles for the Yahui file viewer (MIT; see codemirror.LICENSE.md). Built by Scripts/build-viewer-vendor.mjs. */';
const r = await esbuild.build({
  entryPoints: [join(tool, 'entry.mjs')],
  absWorkingDir: tool,
  bundle: true, minify: true, format: 'iife', globalName: 'CM', target: ['es2020', 'safari16'],
  legalComments: 'none', charset: 'utf8', metafile: true, write: false,
  banner: { js: BANNER },
  // entry.mjs requires the Lezer languages where first used: resolve those requires as imports
  // (the packages' ES modules, sharing @codemirror/* with the rest; not their CommonJS copies).
  plugins: [{
    name: 'require-as-import',
    setup(b) {
      b.onResolve({ filter: /^@codemirror\/lang-/ }, a => a.kind === 'require-call'
        ? b.resolve(a.path, { kind: 'import-statement', resolveDir: a.resolveDir, importer: a.importer })
        : undefined);
    },
  }],
});
const js = r.outputFiles[0].text;

// The packages in the bundle (from esbuild's inputs), each with its version and licence text.
const used = new Map();
for (const [file, info] of Object.entries(Object.values(r.metafile.outputs)[0].inputs)) {
  if (!info.bytesInOutput) continue;
  const m = file.match(/node_modules\/((?:@[^/]+\/)?[^/]+)\//);
  if (m) used.set(m[1], (used.get(m[1]) || 0) + info.bytesInOutput);
}
const pkgs = [...used.keys()].sort().map(name => {
  const dir = join(tool, 'node_modules', name);
  const pj = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  const lic = readdirSync(dir).find(f => /^licen[cs]e/i.test(f));
  if (!lic) throw new Error(`${name}: no licence file`);
  return { name, version: pj.version, license: pj.license, text: readFileSync(join(dir, lic), 'utf8').trim(), bytes: used.get(name) };
});
const bad = pkgs.filter(p => p.license !== 'MIT');
if (bad.length) throw new Error('not MIT: ' + bad.map(p => p.name + ' ' + p.license).join(', '));

const sha = createHash('sha256').update(js).digest('hex');
let md = `# CodeMirror 6 (vendored)

\`codemirror.min.js\` is CodeMirror 6 with the language packages the file
viewer uses (Sources/ChatHost/Resources/Viewer), bundled into one minified
IIFE (\`window.CM\`) by esbuild ${esbuild.version} from
\`Tools/viewer-vendor/entry.mjs\` with the versions pinned in
\`Tools/viewer-vendor/package-lock.json\`
(\`node apple/Packages/YahuiApp/Scripts/build-viewer-vendor.mjs\`; \`--check\`
compares a fresh build with this file). Nothing is changed in the packages.

- Source: the npm registry (https://registry.npmjs.org), packages below
  (https://github.com/codemirror, https://github.com/lezer-parser,
  https://github.com/marijnh)
- Size: ${js.length.toLocaleString('en-US')} bytes
- sha256 of \`codemirror.min.js\`: \`${sha}\`
- Licence: every bundled package is MIT; each one's licence text follows.

| Package | Version | Licence | Bytes in the bundle |
|---|---|---|---|
${pkgs.map(p => `| ${p.name} | ${p.version} | ${p.license} | ${p.bytes.toLocaleString('en-US')} |`).join('\n')}
`;
for (const p of pkgs) md += `\n## ${p.name} ${p.version}\n\n\`\`\`text\n${p.text}\n\`\`\`\n`;

const jsPath = join(out, 'codemirror.min.js'), mdPath = join(out, 'codemirror.LICENSE.md');
if (check) {
  const same = existsSync(jsPath) && readFileSync(jsPath, 'utf8') === js && existsSync(mdPath) && readFileSync(mdPath, 'utf8') === md;
  console.log(same ? 'codemirror.min.js matches a fresh build' : 'codemirror.min.js differs from a fresh build');
  if (!same) process.exitCode = 1;
} else {
  writeFileSync(jsPath, js);
  writeFileSync(mdPath, md);
  console.log(`wrote ${jsPath} (${js.length.toLocaleString('en-US')} bytes, sha256 ${sha}) and its licences (${pkgs.length} packages)`);
}
if (process.argv.includes('--clean')) {
  process.chdir(resolve(app, '..', '..', '..'));
  if (!existsSync('apple/Packages/YahuiApp/Package.swift')) throw new Error(`not the repository root: ${process.cwd()}`);
  rmSync('apple/Packages/YahuiApp/Tools/viewer-vendor/node_modules', { recursive: true, force: true });
}
