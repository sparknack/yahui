// npm ci && npm run build; exact dependencies are pinned by package-lock.json.
import {build} from 'esbuild';
import {readFileSync, writeFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
const dir = fileURLToPath(new URL('.', import.meta.url));
const out = new URL('../../Sources/ChatHost/Resources/Chat/vendor/', import.meta.url);
await build({entryPoints: [dir + 'entry.mjs'], bundle: true, minify: true,
  format: 'iife', globalName: 'YahuiCode', target: ['safari16', 'es2020'], legalComments: 'none',
  banner: {js: '/* highlight.js 11.13.0 (BSD-3-Clause). See highlight.LICENSE.md. Build: Tools/chat-highlight. */'},
  outfile: fileURLToPath(new URL('highlight.min.js', out))});
writeFileSync(new URL('highlight.LICENSE.md', out), readFileSync(dir + 'node_modules/highlight.js/LICENSE'));
