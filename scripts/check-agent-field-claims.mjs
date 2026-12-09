#!/usr/bin/env node
// Field claims of the agent conversation protocol (AGENTS.md, section 3).
//
// Every field of the protocol that reaches the chat page is claimed in
// protocol/agent-field-claims.json as `shown` (drawn for the user), `control`
// (not drawn, drives behaviour) or `unused`. This script:
//   1. extracts the field set from the Rust types (serde wire names, reached
//      from the claims file's `roots`) with a small parser over the source;
//   2. fails on a field without a claim and on a claim without a field;
//   3. for every `shown` / `control` claim, checks the page source mentions
//      the field (see `referenced` below for the heuristic), unless the claim
//      names where it is consumed under another name (`via`);
//   4. checks every word of the `vocabularies` enums appears in the page.
// A claim marked `gap` is a known hole (claimed shown/control, consumed
// nowhere): reported, not failed, and failed once the page does reference it
// (so the mark is removed), unless `name_collision` says another field of
// the same name is what the page references.
//
//   node scripts/check-agent-field-claims.mjs          # check, exit 1 on failure
//   node scripts/check-agent-field-claims.mjs --list   # print the extracted fields
//
// No dependencies. Limits: see protocol/agent-field-claims.json `about`.

import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const CLAIMS = 'protocol/agent-field-claims.json';
const USES = new Set(['shown', 'control', 'unused']);

// ---------------------------------------------------------------- Rust side

/** Removes `//` comments (doc comments included) outside string literals. */
function stripRustComments(src) {
  let out = '', i = 0, inStr = false;
  while (i < src.length) {
    const c = src[i];
    if (inStr) {
      out += c;
      if (c === '\\') { out += src[i + 1] || ''; i += 2; continue; }
      if (c === '"') inStr = false;
      i++;
      continue;
    }
    if (c === '"') { inStr = true; out += c; i++; continue; }
    if (c === '/' && src[i + 1] === '/') { while (i < src.length && src[i] !== '\n') i++; continue; }
    if (c === '/' && src[i + 1] === '*') { const e = src.indexOf('*/', i + 2); i = e < 0 ? src.length : e + 2; continue; }
    out += c; i++;
  }
  return out;
}

/** Index of the bracket closing the one at `open`. */
function matching(src, open) {
  const pairs = { '{': '}', '(': ')', '[': ']', '<': '>' };
  const o = src[open], c = pairs[o];
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === '"') { i++; while (i < src.length && src[i] !== '"') { if (src[i] === '\\') i++; i++; } continue; }
    if (src[i] === o) depth++;
    else if (src[i] === c && !(c === '>' && src[i - 1] === '=')) { if (--depth === 0) return i; }
  }
  throw new Error(`unbalanced ${o} at ${open}`);
}

/** Splits at top-level commas. */
function splitTop(s) {
  const parts = [];
  let depth = 0, cur = '', inStr = false;
  for (let i = 0; i < s.length; i++) {
    const ch = s[i];
    if (inStr) { cur += ch; if (ch === '\\') { cur += s[++i]; } else if (ch === '"') inStr = false; continue; }
    if (ch === '"') { inStr = true; cur += ch; continue; }
    if ('{([<'.includes(ch)) depth++;
    else if ('})]>'.includes(ch) && !(ch === '>' && s[i - 1] === '=')) depth--;
    if (ch === ',' && depth === 0) { parts.push(cur); cur = ''; continue; }
    cur += ch;
  }
  if (cur.trim()) parts.push(cur);
  return parts.map(p => p.trim()).filter(Boolean);
}

/** Leading `#[...]` attributes of a segment, and the rest. */
function takeAttrs(seg) {
  const attrs = [];
  let s = seg.trim();
  while (s.startsWith('#[')) {
    const e = matching(s, 1);
    attrs.push(s.slice(2, e));
    s = s.slice(e + 2).trim();
  }
  return { attrs, rest: s };
}

function serdeArg(attrs, key) {
  for (const a of attrs) {
    if (!a.startsWith('serde')) continue;
    const m = a.match(new RegExp(`\\b${key}\\s*=\\s*"([^"]*)"`));
    if (m) return m[1];
  }
  return null;
}
const serdeFlag = (attrs, key) => attrs.some(a => a.startsWith('serde') && new RegExp(`\\b${key}\\b(?!\\s*=)`).test(a));

function snake(name) { return name.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase(); }
function renamed(name, rule) {
  if (rule === 'snake_case') return snake(name);
  if (rule === 'lowercase') return name.toLowerCase();
  return name;
}

/** Named fields `pub name: Type` of a brace body. */
function parseFields(body) {
  const fields = [];
  for (const seg of splitTop(body)) {
    const { attrs, rest } = takeAttrs(seg);
    const m = rest.match(/^(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:\s*([\s\S]+)$/);
    if (!m) continue;
    if (serdeFlag(attrs, 'skip') || serdeFlag(attrs, 'skip_serializing')) continue;
    fields.push({ rust: m[1], wire: serdeArg(attrs, 'rename') || m[1], type: m[2].trim(), flatten: serdeFlag(attrs, 'flatten') });
  }
  return fields;
}

/**
 * The serialized types of the given files: structs (named fields), tagged
 * enums (variants with fields), plain enums and open enums (wire words).
 */
export function extractTypes(files) {
  const types = new Map();
  for (const f of files) {
    const src = stripRustComments(readFileSync(join(ROOT, f), 'utf8'));
    const re = /pub\s+(struct|enum)\s+(\w+)\s*(?:<[^>{]*>)?\s*\{/g;
    let m;
    while ((m = re.exec(src))) {
      const [, what, name] = m;
      const open = m.index + m[0].length - 1;
      const close = matching(src, open);
      const body = src.slice(open + 1, close);
      // The attributes right before the item (derive, serde).
      const head = src.slice(Math.max(0, m.index - 600), m.index);
      const attrBlock = head.match(/((?:\s*#\[[^\]]*(?:\[[^\]]*\][^\]]*)*\])*)\s*$/);
      const attrs = attrBlock ? [...attrBlock[1].matchAll(/#\[([\s\S]*?)\]\s*(?=#\[|$)/g)].map(x => x[1]) : [];
      const serialized = attrs.some(a => /Serialize|uniffi::Record/.test(a));
      const inMacro = /open_enum!\s*\{\s*(?:#\[[^\]]*\]\s*)*$/.test(src.slice(Math.max(0, m.index - 400), m.index));
      if (what === 'struct') {
        if (!serialized) continue;
        types.set(name, { kind: 'struct', file: f, fields: parseFields(body) });
      } else if (inMacro || /=>/.test(body)) {
        const words = [...body.matchAll(/(\w+)\s*=>\s*"([^"]*)"/g)].map(x => x[2]);
        types.set(name, { kind: 'words', file: f, words, open: true });
      } else {
        if (!serialized) continue;
        const tag = serdeArg(attrs, 'tag');
        const rule = serdeArg(attrs, 'rename_all');
        const variants = [];
        for (const seg of splitTop(body)) {
          const { attrs: va, rest } = takeAttrs(seg);
          const vm = rest.match(/^(\w+)\s*([({][\s\S]*)?$/);
          if (!vm) continue;
          const wire = serdeArg(va, 'rename') || renamed(vm[1], rule);
          const shape = vm[2] ? vm[2].trim() : '';
          if (!shape) variants.push({ name: vm[1], wire, unit: true });
          else if (shape[0] === '(') variants.push({ name: vm[1], wire, newtype: shape.slice(1, -1).trim() });
          else variants.push({ name: vm[1], wire, fields: parseFields(shape.slice(1, -1)) });
        }
        if (variants.every(v => v.unit)) types.set(name, { kind: 'words', file: f, words: variants.map(v => v.wire), open: false });
        else types.set(name, { kind: 'tagged', file: f, tag, variants });
      }
    }
  }
  return types;
}

/** Type names mentioned in a Rust type expression. */
const typeNames = t => [...t.matchAll(/\b([A-Z]\w*)\b/g)].map(x => x[1]);

/**
 * Wire fields reachable from `roots`: `Type.field` for struct fields,
 * `Enum.tag` for a tagged enum's tag, `Enum.variant.field` for a struct
 * variant's fields. Newtype variants and `flatten` fields contribute their
 * own type's fields under that type's name.
 */
export function reachableFields(types, roots) {
  const fields = new Map(); // key -> {type, wire, rust type, file}
  const seen = new Set();
  const queue = [...roots];
  const follow = t => { for (const n of typeNames(t)) if (types.has(n) && !seen.has(n)) queue.push(n); };
  while (queue.length) {
    const name = queue.shift();
    if (seen.has(name)) continue;
    seen.add(name);
    const t = types.get(name);
    if (!t) throw new Error(`root or field type ${name} not found in the protocol sources`);
    if (t.kind === 'struct') {
      for (const f of t.fields) {
        if (!f.flatten) fields.set(`${name}.${f.wire}`, { owner: name, wire: f.wire, type: f.type, file: t.file });
        follow(f.type);
      }
    } else if (t.kind === 'tagged') {
      if (t.tag) fields.set(`${name}.${t.tag}`, { owner: name, wire: t.tag, type: 'tag', file: t.file });
      for (const v of t.variants) {
        if (v.newtype) follow(v.newtype);
        for (const f of v.fields || []) {
          fields.set(`${name}.${v.wire}.${f.wire}`, { owner: name, wire: f.wire, type: f.type, file: t.file });
          follow(f.type);
        }
      }
    }
  }
  return { fields, reached: seen };
}

// ---------------------------------------------------------------- page side

/** Removes JS comments: block comments and `//` comments that follow white space or punctuation (not `http://`). */
function stripJsComments(src) {
  return src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[\s;{}(),])\/\/[^\n]*/g, '$1');
}

/**
 * Whether code mentions a wire field: as a property (`.f`, `?.f`, `['f']`),
 * an object key (`f:`), a quoted word (`'f'`, `"f"`) or a destructured name
 * (`{ f, …}`). The name alone anywhere would match prose and locals.
 */
export function referenced(code, field) {
  const f = field.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return new RegExp(`(?:\\.|\\?\\.)${f}\\b|\\[\\s*['"\`]${f}['"\`]\\s*\\]|['"\`]${f}['"\`]|(?<![\\w.?])${f}\\s*:(?!:)|[{,]\\s*${f}\\s*(?=[,}=])`).test(code);
}

// ---------------------------------------------------------------- the check

/** `sources`: page file name -> source text, in place of the files on disk (tests). */
export function check({ sources } = {}) {
  const claims = JSON.parse(readFileSync(join(ROOT, CLAIMS), 'utf8'));
  const types = extractTypes(claims.sources);
  const { fields } = reachableFields(types, claims.roots);
  const read = f => (sources && f in sources ? sources[f] : readFileSync(join(ROOT, claims.page.dir, f), 'utf8'));
  const page = Object.fromEntries(claims.page.files.map(f => [f, stripJsComments(read(f))]));
  const drawing = claims.page.files.filter(f => !claims.page.reshape_only.includes(f));
  const errors = [], gaps = [];

  for (const key of fields.keys()) if (!claims.fields[key]) errors.push(`${key}: no claim (add it to ${CLAIMS})`);
  for (const [key, c] of Object.entries(claims.fields)) {
    if (!fields.has(key)) { errors.push(`${key}: claimed, but no such field reaches the page (removed or renamed?)`); continue; }
    if (!USES.has(c.use)) { errors.push(`${key}: use must be shown, control or unused (is ${JSON.stringify(c.use)})`); continue; }
    if (!c.note) errors.push(`${key}: no note`);
    if (c.use === 'unused') { if (c.gap) errors.push(`${key}: an unused field cannot be a gap`); continue; }
    const wire = fields.get(key).wire;
    // `shown` must be mentioned where the page draws (projection.js only reshapes); `control` anywhere.
    const where = c.use === 'shown' ? drawing : claims.page.files;
    let found;
    if (c.via) {
      const code = page[c.via.file];
      if (code === undefined) { errors.push(`${key}: via names ${c.via.file}, not a page file`); continue; }
      found = new RegExp(`\\b${c.via.symbol.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`).test(code);
      if (!found) { errors.push(`${key}: via ${c.via.file} ${c.via.symbol}, which is not in that file`); continue; }
    } else {
      found = where.some(f => referenced(page[f], wire));
    }
    if (c.name_collision && !c.gap) errors.push(`${key}: name_collision only goes with gap`);
    if (c.gap) {
      if (found && !c.name_collision) errors.push(`${key}: marked gap, but the page now references "${wire}": remove "gap" (or add "name_collision" if another field's use matched)`);
      else gaps.push(`${key} (${c.use}): ${c.gap}`);
    } else if (!found) {
      errors.push(`${key}: claimed ${c.use}, but ${where.join(' / ')} never mention "${wire}" (draw it, add "via", or mark "gap")`);
    }
  }

  // Reason codes: every word of these enums has words on the page, or is
  // listed in `vocabulary_unused` with why it cannot reach the page.
  const all = Object.values(page).join('\n');
  const exempt = claims.vocabulary_unused || {};
  for (const name of claims.vocabularies) {
    const t = types.get(name);
    if (!t || t.kind !== 'words') { errors.push(`vocabulary ${name}: not a word enum in the sources`); continue; }
    for (const w of t.words) if (!exempt[`${name}.${w}`] && !referenced(all, w)) errors.push(`vocabulary ${name}: the page has no words for "${w}"`);
  }
  for (const k of Object.keys(exempt)) {
    const [name, w] = k.split('.');
    if (!(types.get(name)?.words || []).includes(w)) errors.push(`vocabulary_unused ${k}: no such word`);
  }
  return { errors, gaps, fields };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  if (process.argv.includes('--list')) {
    const claims = JSON.parse(readFileSync(join(ROOT, CLAIMS), 'utf8'));
    const { fields } = reachableFields(extractTypes(claims.sources), claims.roots);
    for (const [k, v] of fields) console.log(`${k}\t${v.type}`);
    process.exit(0);
  }
  const { errors, gaps, fields } = check();
  for (const g of gaps) console.log(`gap: ${g}`);
  for (const e of errors) console.error(`error: ${e}`);
  console.log(`${fields.size} fields, ${gaps.length} known gaps, ${errors.length} errors`);
  process.exit(errors.length ? 1 : 0);
}
