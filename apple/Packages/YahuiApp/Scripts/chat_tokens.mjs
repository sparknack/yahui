#!/usr/bin/env node
// The chat web view's tokens: CSS custom properties rendered from the app's
// DesignSystem tokens.json by the repo's token generator (the same render()
// that produced DesignTokens.generated.swift), so web and native share one
// source. Run by chat_assets.py.
//   node chat_tokens.mjs <tokens.json> [<out.css>]   (no out.css: to stdout)
import {readFileSync, writeFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const {render} = await import(resolve(here, '../../../../scripts/generate-design-tokens.mjs'));
const [src, out] = process.argv.slice(2);
const {css} = render(JSON.parse(readFileSync(src, 'utf8')));
const text = css.replace(/^\/\*[^\n]*\*\//, '/* Generated from apple/Packages/YahuiApp/Sources/DesignSystem/tokens.json by Scripts/chat_assets.py. Do not edit. */');
if (out) writeFileSync(out, text);
else process.stdout.write(text);
