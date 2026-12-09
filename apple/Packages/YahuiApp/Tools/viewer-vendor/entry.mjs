// What the file viewer page (Sources/ChatHost/Resources/Viewer/viewer.js)
// takes from CodeMirror 6, bundled by Scripts/build-viewer-vendor.mjs into
// one script that defines `window.CM`. One file (no dynamic imports: the page
// is offline); the Lezer languages initialised when first used (below).
export { EditorState, EditorSelection, Compartment, StateEffect, StateField, RangeSetBuilder, Text } from '@codemirror/state';
export {
  EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars,
  drawSelection, Decoration, ViewPlugin, WidgetType, scrollPastEnd, showPanel,
} from '@codemirror/view';
export { defaultKeymap, selectAll, cursorDocStart, cursorDocEnd } from '@codemirror/commands';
export {
  search, searchKeymap, openSearchPanel, closeSearchPanel, searchPanelOpen, gotoLine, highlightSelectionMatches,
  SearchQuery, setSearchQuery, getSearchQuery, findNext, findPrevious,
} from '@codemirror/search';
export {
  syntaxHighlighting, foldGutter, foldKeymap, codeFolding, bracketMatching, StreamLanguage, LanguageSupport,
  LanguageDescription, ensureSyntaxTree, syntaxTreeAvailable,
} from '@codemirror/language';
export { classHighlighter } from '@lezer/highlight';

import { StreamLanguage } from '@codemirror/language';
// The Lezer languages are required where first used, not imported: esbuild then runs a package's
// module (its parser tables) only when a file of that language is first shown, not on every page
// load. (Their code is still in the one script; the legacy modes below are small and stay imports.)
/* global require */
const rust = (...a) => require('@codemirror/lang-rust').rust(...a);
const python = (...a) => require('@codemirror/lang-python').python(...a);
const javascript = (...a) => require('@codemirror/lang-javascript').javascript(...a);
const json = (...a) => require('@codemirror/lang-json').json(...a);
const yaml = (...a) => require('@codemirror/lang-yaml').yaml(...a);
const markdown = (...a) => require('@codemirror/lang-markdown').markdown(...a);
const html = (...a) => require('@codemirror/lang-html').html(...a);
const css = (...a) => require('@codemirror/lang-css').css(...a);
const go = (...a) => require('@codemirror/lang-go').go(...a);
const cpp = (...a) => require('@codemirror/lang-cpp').cpp(...a);
const java = (...a) => require('@codemirror/lang-java').java(...a);
const sql = (...a) => require('@codemirror/lang-sql').sql(...a);
import { toml } from '@codemirror/legacy-modes/mode/toml';
import { shell } from '@codemirror/legacy-modes/mode/shell';
import { swift } from '@codemirror/legacy-modes/mode/swift';
import { diff } from '@codemirror/legacy-modes/mode/diff';
import { dockerFile } from '@codemirror/legacy-modes/mode/dockerfile';
import { properties } from '@codemirror/legacy-modes/mode/properties';
import { protobuf } from '@codemirror/legacy-modes/mode/protobuf';
import { ruby } from '@codemirror/legacy-modes/mode/ruby';
import { lua } from '@codemirror/legacy-modes/mode/lua';
import { kotlin, csharp, scala, objectiveC } from '@codemirror/legacy-modes/mode/clike';
import { cmake } from '@codemirror/legacy-modes/mode/cmake';

const legacy = mode => () => StreamLanguage.define(mode);

/** Language id → a function that makes its support (an extension). */
export const languages = {
  rust: () => rust(),
  python: () => python(),
  javascript: () => javascript(),
  jsx: () => javascript({ jsx: true }),
  typescript: () => javascript({ typescript: true }),
  tsx: () => javascript({ jsx: true, typescript: true }),
  json: () => json(),
  yaml: () => yaml(),
  markdown: () => markdown({ codeLanguages: info => fenced(info) }),
  html: () => html(),
  css: () => css(),
  go: () => go(),
  c: () => cpp(),
  cpp: () => cpp(),
  java: () => java(),
  sql: () => sql(),
  toml: legacy(toml),
  shell: legacy(shell),
  swift: legacy(swift),
  diff: legacy(diff),
  dockerfile: legacy(dockerFile),
  properties: legacy(properties),
  protobuf: legacy(protobuf),
  ruby: legacy(ruby),
  lua: legacy(lua),
  kotlin: legacy(kotlin),
  csharp: legacy(csharp),
  scala: legacy(scala),
  objectivec: legacy(objectiveC),
  cmake: legacy(cmake),
};

// Fenced code in Markdown: the languages above by their usual fence names.
const FENCE = {
  rs: 'rust', rust: 'rust', py: 'python', python: 'python', js: 'javascript', javascript: 'javascript', mjs: 'javascript',
  jsx: 'jsx', ts: 'typescript', typescript: 'typescript', tsx: 'tsx', json: 'json', jsonc: 'json', yaml: 'yaml', yml: 'yaml',
  md: 'markdown', markdown: 'markdown', html: 'html', xml: 'html', css: 'css', go: 'go', golang: 'go', c: 'c', h: 'c',
  cpp: 'cpp', 'c++': 'cpp', cc: 'cpp', hpp: 'cpp', java: 'java', sql: 'sql', toml: 'toml', sh: 'shell', bash: 'shell',
  zsh: 'shell', shell: 'shell', console: 'shell', swift: 'swift', diff: 'diff', patch: 'diff', dockerfile: 'dockerfile',
  docker: 'dockerfile', ini: 'properties', properties: 'properties', env: 'properties', proto: 'protobuf', protobuf: 'protobuf',
  rb: 'ruby', ruby: 'ruby', lua: 'lua', kt: 'kotlin', kotlin: 'kotlin', cs: 'csharp', csharp: 'csharp', scala: 'scala',
  objc: 'objectivec', 'objective-c': 'objectivec', cmake: 'cmake',
};
const fenceCache = new Map();
function fenced(info) {
  const id = FENCE[String(info || '').trim().toLowerCase()];
  if (!id) return null;
  if (!fenceCache.has(id)) {
    const s = languages[id]();
    // A LanguageSupport carries its language; a legacy mode is one.
    fenceCache.set(id, s.language || s);
  }
  return fenceCache.get(id);
}

// The merge (diff) view: the Changes tab's diff tabs (unified and side by side), stepping
// through changes, collapsed unchanged regions (about 30 KB).
export { MergeView, unifiedMergeView, getChunks, goToNextChunk, goToPreviousChunk, uncollapseUnchanged } from '@codemirror/merge';
