#!/usr/bin/env node
/**
 * Design token generator.
 *
 * Source: apple/Packages/YahuiApp/Sources/DesignSystem/tokens.json, the only
 * place where colors, type, spacing, radii, shadows, materials, opacities,
 * motion and native layout sizes are defined.
 *
 * Outputs (never edit them by hand; rerun `node scripts/generate-design-tokens.mjs`):
 *   - Sources/DesignSystem/DesignTokens.generated.swift (native)
 *   - the chat page's CSS custom properties: apple/Packages/YahuiApp/Scripts/chat_tokens.mjs
 *     (run by chat_assets.py) renders them with render() below (web)
 *
 * Schema
 *   Every group holds `tokens: [{name, value, usage, platforms?}]`. `platforms`
 *   is ["web"], ["native"] or both (default); a group may set it for all of its
 *   tokens. Web tokens become CSS custom properties `--<name>`; native tokens
 *   become Swift constants. Token names are kebab-case and unique across all
 *   groups (type styles have their own namespace, `--type-<name>`).
 *
 *   Swift naming: camelCase of the token name with the group prefix removed
 *   (`radius-plate` -> DesignTokens.Radius.plate, `motion-hover-fade` ->
 *   DesignTokens.Motion.hoverFade, `mac-sidebar-inset` -> DesignTokens.Layout.macSidebarInset,
 *   `shadow-toast` -> ShadowToken.toast, `surface-toast` -> SurfaceToken.toast,
 *   `agent-claude` -> ColorToken.agentClaude, type `mac-tab-label` -> TypeToken.macTabLabel).
 *
 *   Colors (`color.tokens`): the value is one color for every theme or a map
 *   with one color per root theme (`{"light": ..., "dark": ...}`). A color is
 *     #rrggbb | #rrggbbaa          sRGB hex
 *     system:<name>                platform semantic color (native only):
 *                                  label, secondaryLabel, tertiaryLabel,
 *                                  quaternaryLabel, separator, accent,
 *                                  textBackground, windowBackground,
 *                                  controlBackground, orange
 *   followed optionally by `@<alpha>`, where alpha is a number 0...1 or the
 *   name of an `opacity` token (`system:label@opacity-hover`).
 *
 *   Themes (`color.themes`): `{id, name, appearance: "light"|"dark", base?, colors?}`.
 *   A root theme (no `base`) takes its values from the token maps. A derived
 *   theme takes every value from its `base` and overrides some in `colors`
 *   (`{"<token>": "<color>"}`). `color.defaults` names the themes used for the
 *   System preference in light and in dark appearance.
 *
 *   Adding a theme: append `{"id": "midnight", "name": "Midnight",
 *   "appearance": "dark", "base": "dark", "colors": {"text": "#f0f0ff"}}` to
 *   `color.themes`, rerun this script, and it is selectable everywhere (native
 *   Theme.all, CSS `[data-theme="midnight"]`).
 *
 *   Type styles (`type.groups[].styles[]`): web styles use `fontSize` (em|rem|px; em scales with the pane root),
 *   optional `lineHeight`, `fontWeight`; native styles use `fontSize` (px = pt)
 *   or a SwiftUI `textStyle`, `fontWeight`, optional `design`.
 *   Shadows: CSS strings (web) or `{color: <color token>, radius, x, y}` (native).
 *   Surfaces (native): a style `{glass: regular|clear, tint?: <color token>, fill?: <color token>, interactive?}`
 *   (`fill` is drawn inside the glass shape, over the glass and under the content)
 *   or `{material: ultraThin|thin|regular|thick|ultraThick|bar}`, or a map with one
 *   style per glass appearance level (`{"light": {...}, "standard": {...}, ...}`).
 *   `surface.appearances` lists the levels (`[{id, name}]`, the Settings › Appearance
 *   choice, Swift `GlassAppearance`) and names the `default` one; a single style
 *   applies to every level. Adding a level means adding it there and giving every
 *   per-level surface a style for it.
 *   Lengths are px (1px = 1pt natively; web-only lengths may be em, relative to the
 *   text they space), durations s|ms, opacities numbers.
 *   Easing curves (`easing`): `cubic-bezier(x1, y1, x2, y2)` with x in 0...1; CSS gets the
 *   value as written, Swift a `UnitCurve` (DesignTokens.Easing.easeStandard).
 */
import {readFileSync, writeFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const packageRoot = resolve(repoRoot, 'apple/Packages/YahuiApp');
// The Swift tokens here; the chat page's CSS from the same tokens comes through
// apple/Packages/YahuiApp/Scripts/chat_tokens.mjs (chat_assets.py).
export const paths = {
  tokens: resolve(packageRoot, 'Sources/DesignSystem/tokens.json'),
  swift: resolve(packageRoot, 'Sources/DesignSystem/DesignTokens.generated.swift'),
};

const SOURCE = 'apple/Packages/YahuiApp/Sources/DesignSystem/tokens.json';
const HEADER = `Generated from ${SOURCE} by scripts/generate-design-tokens.mjs. Do not edit.`;
const PLATFORMS = ['web', 'native'];
const APPEARANCES = ['light', 'dark'];
const SYSTEM_COLORS = ['label', 'secondaryLabel', 'tertiaryLabel', 'quaternaryLabel', 'separator', 'accent',
  'textBackground', 'windowBackground', 'controlBackground', 'orange'];
const TEXT_STYLES = ['largeTitle', 'title', 'title2', 'title3', 'headline', 'subheadline', 'body', 'callout',
  'footnote', 'caption', 'caption2'];
const FONT_DESIGNS = ['default', 'monospaced', 'rounded', 'serif'];
const WEIGHTS = {100: 'ultraLight', 200: 'thin', 300: 'light', 400: 'regular', 500: 'medium', 600: 'semibold',
  700: 'bold', 800: 'heavy', 900: 'black'};
const GLASS_VARIANTS = ['regular', 'clear'];
const MATERIALS = ['ultraThin', 'thin', 'regular', 'thick', 'ultraThick', 'bar'];
const NAME = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
const TERMINAL_PALETTE = /^(terminal-(background|foreground|cursor)|ansi-\d\d)$/;
const TOP_LEVEL = ['name', 'version', 'color', 'type', 'spacing', 'radius', 'shadow', 'material', 'motion',
  'easing', 'opacity', 'surface', 'layout', 'meta'];

/** Groups of `tokens: [{name, value, usage, platforms?}]`, validated per kind in compile(). */
const TOKEN_GROUPS = ['spacing', 'radius', 'layout', 'motion', 'easing', 'opacity', 'material', 'shadow', 'surface'];
const NUMBER = '(-?\\d+(?:\\.\\d+)?)';
const CUBIC_BEZIER = new RegExp(`^cubic-bezier\\(${NUMBER}, ${NUMBER}, ${NUMBER}, ${NUMBER}\\)$`);

class TokenError extends Error {}
function fail(message) { throw new TokenError(message); }
function check(condition, message) { if (!condition) fail(message); }

function swiftName(name, group) {
  const bare = group && name.startsWith(`${group}-`) ? name.slice(group.length + 1) : name;
  const camel = bare.replace(/-([a-z0-9])/g, (_, c) => c.toUpperCase());
  return SWIFT_KEYWORDS.has(camel) ? `\`${camel}\`` : camel;
}
const SWIFT_KEYWORDS = new Set(['default', 'case', 'class', 'enum', 'func', 'import', 'in', 'is', 'let', 'var',
  'return', 'self', 'static', 'struct', 'switch', 'true', 'false', 'nil', 'where', 'while', 'for', 'if', 'else',
  'do', 'try', 'throw', 'repeat', 'break', 'continue', 'operator', 'protocol', 'extension', 'internal', 'public',
  'private', 'init', 'deinit', 'subscript', 'typealias', 'as', 'super', 'Type', 'some', 'any']);

function onlyKeys(object, allowed, where) {
  check(object && typeof object === 'object' && !Array.isArray(object), `${where}: expected an object`);
  for (const key of Object.keys(object)) check(allowed.includes(key), `${where}: unknown key "${key}"`);
}

function platformsOf(token, group, where) {
  const platforms = token.platforms ?? group.platforms ?? PLATFORMS;
  check(Array.isArray(platforms) && platforms.length > 0 && platforms.every(p => PLATFORMS.includes(p))
    && new Set(platforms).size === platforms.length, `${where}: platforms must be a non-empty subset of ${PLATFORMS.join(', ')}`);
  return {web: platforms.includes('web'), native: platforms.includes('native')};
}

// px everywhere; web-only lengths may also be em, relative to the text they space.
function parseLength(token) {
  const match = typeof token.value === 'string' && /^(\d+(?:\.\d+)?)(px|em)$/.exec(token.value);
  check(match && (match[2] === 'px' || !token.native),
    `${token.where}: length "${token.value}" must be a px value${token.native ? '' : ' or, web-only, an em value'}`);
  return Number(match[1]);
}

function parseDuration(value, where) {
  const match = typeof value === 'string' && /^(\d+(?:\.\d+)?)(s|ms)$/.exec(value);
  check(match, `${where}: duration "${value}" must be in s or ms`);
  return match[2] === 's' ? Number(match[1]) : Number(match[1]) / 1000;
}

function swiftNumber(number) {
  return String(number);
}

/** Validates the file and returns a normalized model; throws TokenError on any problem. */
export function compile(tokens) {
  onlyKeys(tokens, TOP_LEVEL, 'tokens.json');
  const cssNames = new Set();
  const claim = (name, where) => {
    check(typeof name === 'string' && NAME.test(name), `${where}: invalid token name "${name}"`);
    check(!cssNames.has(name), `${where}: duplicate token name "${name}"`);
    cssNames.add(name);
  };
  for (const family of ['sans', 'mono']) claim(`font-${family}`, `type.families.${family}`);

  // Opacity first: colors may reference it.
  const groups = {};
  for (const key of TOKEN_GROUPS) {
    const group = tokens[key];
    check(group, `missing group "${key}"`);
    onlyKeys(group, key === 'surface' ? ['note', 'platforms', 'appearances', 'tokens'] : ['note', 'platforms', 'tokens'], key);
    check(Array.isArray(group.tokens), `${key}.tokens must be an array`);
    groups[key] = group.tokens.map((token, index) => {
      const where = `${key}.tokens[${index}] ${token?.name ?? ''}`.trim();
      onlyKeys(token, ['name', 'value', 'usage', 'platforms'], where);
      claim(token.name, where);
      check(typeof token.usage === 'string' && token.usage.trim(), `${where}: missing usage`);
      return {name: token.name, value: token.value, usage: token.usage, where, ...platformsOf(token, group, where)};
    });
  }
  const opacities = new Map();
  for (const token of groups.opacity) {
    check(typeof token.value === 'number' && token.value >= 0 && token.value <= 1, `${token.where}: opacity must be a number 0...1`);
    opacities.set(token.name, token.value);
  }

  // Colors and themes.
  const color = tokens.color;
  onlyKeys(color, ['defaults', 'themes', 'tokens'], 'color');
  check(Array.isArray(color.themes) && color.themes.length, 'color.themes must be a non-empty array');
  const themes = new Map();
  color.themes.forEach((theme, index) => {
    const where = `color.themes[${index}]`;
    onlyKeys(theme, ['id', 'name', 'appearance', 'base', 'colors'], where);
    check(typeof theme.id === 'string' && NAME.test(theme.id), `${where}: invalid id "${theme.id}"`);
    check(theme.id !== 'system', `${where}: "system" is reserved for the System preference`);
    check(!themes.has(theme.id), `${where}: duplicate theme id "${theme.id}"`);
    check(typeof theme.name === 'string' && theme.name.trim(), `${where}: missing name`);
    check(APPEARANCES.includes(theme.appearance), `${where}: appearance must be light or dark`);
    themes.set(theme.id, theme);
  });
  for (const theme of themes.values()) {
    if (theme.base === undefined) {
      check(theme.colors === undefined, `theme ${theme.id}: a root theme takes its colors from the token maps, not "colors"`);
      continue;
    }
    check(themes.has(theme.base), `theme ${theme.id}: unknown base "${theme.base}"`);
    const seen = new Set([theme.id]);
    for (let t = themes.get(theme.base); t; t = t.base === undefined ? null : themes.get(t.base)) {
      check(!seen.has(t.id), `theme ${theme.id}: base cycle`);
      seen.add(t.id);
    }
  }
  const rootThemes = [...themes.values()].filter(theme => theme.base === undefined).map(theme => theme.id);
  onlyKeys(color.defaults, APPEARANCES, 'color.defaults');
  for (const appearance of APPEARANCES) {
    const id = color.defaults[appearance];
    check(themes.has(id), `color.defaults.${appearance}: unknown theme "${id}"`);
    check(themes.get(id).appearance === appearance, `color.defaults.${appearance}: theme "${id}" is not a ${appearance} theme`);
  }

  check(Array.isArray(color.tokens), 'color.tokens must be an array');
  const colorTokens = color.tokens.map((token, index) => {
    const where = `color.tokens[${index}] ${token?.name ?? ''}`.trim();
    onlyKeys(token, ['name', 'value', 'usage', 'platforms'], where);
    claim(token.name, where);
    check(typeof token.usage === 'string' && token.usage.trim(), `${where}: missing usage`);
    return {name: token.name, value: token.value, usage: token.usage, where, ...platformsOf(token, color, where)};
  });
  const colorByName = new Map(colorTokens.map(token => [token.name, token]));
  const parseColor = (value, where, token) => {
    check(typeof value === 'string', `${where}: color must be a string`);
    const [base, alphaText, extra] = value.split('@');
    check(extra === undefined, `${where}: unknown color syntax "${value}"`);
    let alpha = 1;
    if (alphaText !== undefined) {
      if (opacities.has(alphaText)) alpha = opacities.get(alphaText);
      else {
        check(/^(0(\.\d+)?|1(\.0+)?)$/.test(alphaText), `${where}: unknown alpha "${alphaText}" in "${value}"`);
        alpha = Number(alphaText);
      }
    }
    const hex = /^#([0-9a-fA-F]{6})([0-9a-fA-F]{2})?$/.exec(base);
    if (hex) {
      const rgb = hex[1].toLowerCase();
      const ownAlpha = hex[2] === undefined ? 255 : parseInt(hex[2], 16);
      const a = Math.round(ownAlpha * alpha);
      const css = alphaText === undefined ? value : `#${rgb}${a === 255 ? '' : a.toString(16).padStart(2, '0')}`;
      return {kind: 'hex', rgba: (parseInt(rgb, 16) * 256 + a) >>> 0, css};
    }
    const system = /^system:([A-Za-z]+)$/.exec(base);
    check(system, `${where}: unknown color syntax "${value}"`);
    check(SYSTEM_COLORS.includes(system[1]), `${where}: unknown system color "${system[1]}"`);
    check(!token.web, `${where}: system colors exist only natively; mark "${token.name}" "platforms": ["native"]`);
    return {kind: 'system', name: system[1], alpha};
  };

  // Resolve every theme completely.
  const resolved = new Map();
  const resolveTheme = id => {
    if (resolved.has(id)) return resolved.get(id);
    const theme = themes.get(id);
    const values = new Map();
    if (theme.base === undefined) {
      for (const token of colorTokens) {
        const raw = token.value;
        if (typeof raw === 'string') { values.set(token.name, parseColor(raw, token.where, token)); continue; }
        onlyKeys(raw, rootThemes, `${token.where} value`);
        check(raw[id] !== undefined, `${token.where}: missing value for theme "${id}"`);
        values.set(token.name, parseColor(raw[id], `${token.where} (${id})`, token));
      }
    } else {
      for (const [name, value] of resolveTheme(theme.base)) values.set(name, value);
      for (const [name, value] of Object.entries(theme.colors ?? {})) {
        const token = colorByName.get(name);
        check(token, `theme ${id}: colors overrides unknown token "${name}"`);
        values.set(name, parseColor(value, `theme ${id} colors.${name}`, token));
      }
    }
    resolved.set(id, values);
    return values;
  };
  const themeList = [...themes.values()].map(theme => ({
    id: theme.id, name: theme.name, appearance: theme.appearance, colors: resolveTheme(theme.id),
  }));
  // libghostty takes RGB: the terminal palette must be opaque hex in every theme.
  for (const theme of themeList) {
    for (const [name, value] of theme.colors) {
      if (!TERMINAL_PALETTE.test(name)) continue;
      check(value.kind === 'hex' && (value.rgba & 0xff) === 0xff, `theme ${theme.id}: ${name} must be an opaque #rrggbb color`);
    }
  }
  const nativeColor = (name, where) => {
    const token = colorByName.get(name);
    check(token && token.native, `${where}: "${name}" is not a native color token`);
    return name;
  };

  // Simple groups.
  for (const token of groups.spacing.concat(groups.radius, groups.layout)) token.number = parseLength(token);
  for (const token of groups.motion) token.seconds = parseDuration(token.value, token.where);
  for (const token of groups.easing) {
    const match = typeof token.value === 'string' && CUBIC_BEZIER.exec(token.value);
    check(match, `${token.where}: easing "${token.value}" must be cubic-bezier(x1, y1, x2, y2)`);
    token.points = match.slice(1).map(Number);
    check(token.points[0] >= 0 && token.points[0] <= 1 && token.points[2] >= 0 && token.points[2] <= 1,
      `${token.where}: cubic-bezier x values must be within 0...1`);
  }
  for (const token of groups.material) {
    check(typeof token.value === 'string', `${token.where}: value must be a CSS string`);
    check(!token.native, `${token.where}: material values are CSS; mark the group "platforms": ["web"]`);
  }
  for (const token of groups.shadow) {
    if (typeof token.value === 'string') {
      check(!token.native, `${token.where}: CSS shadows are web-only; mark "platforms": ["web"]`);
      continue;
    }
    check(!token.web, `${token.where}: structured shadows are native-only; mark "platforms": ["native"]`);
    onlyKeys(token.value, ['color', 'radius', 'x', 'y'], token.where);
    nativeColor(token.value.color, token.where);
    for (const key of ['radius', 'x', 'y']) check(typeof token.value[key] === 'number', `${token.where}: ${key} must be a number`);
  }
  const glassAppearances = compileGlassAppearances(tokens.surface.appearances);
  const levelIDs = glassAppearances.levels.map(level => level.id);
  const surfaceStyle = (value, where) => {
    if (value?.material !== undefined) {
      onlyKeys(value, ['material'], where);
      check(MATERIALS.includes(value.material), `${where}: unknown material "${value.material}"`);
    } else {
      onlyKeys(value, ['glass', 'tint', 'fill', 'interactive'], where);
      check(GLASS_VARIANTS.includes(value.glass), `${where}: unknown glass "${value.glass}"`);
      if (value.tint !== undefined) nativeColor(value.tint, where);
      if (value.fill !== undefined) nativeColor(value.fill, where);
      check(value.interactive === undefined || typeof value.interactive === 'boolean', `${where}: interactive must be a boolean`);
    }
    return value;
  };
  for (const token of groups.surface) {
    check(!token.web, `${token.where}: surfaces are native-only`);
    const value = token.value;
    const perLevel = value && typeof value === 'object' && value.glass === undefined && value.material === undefined;
    if (perLevel) {
      onlyKeys(value, levelIDs, token.where);
      for (const id of levelIDs) check(value[id] !== undefined, `${token.where}: missing style for glass appearance "${id}"`);
    }
    token.styles = perLevel ? Object.fromEntries(levelIDs.map(id => [id, surfaceStyle(value[id], `${token.where} (${id})`)])) :
      {all: surfaceStyle(value, token.where)};
  }

  // Type.
  const type = tokens.type;
  onlyKeys(type, ['fonts', 'families', 'groups'], 'type');
  onlyKeys(type.families, ['sans', 'mono'], 'type.families');
  for (const family of ['sans', 'mono']) check(typeof type.families[family] === 'string', `type.families.${family} must be a string`);
  const typeNames = new Set();
  const typeStyles = [];
  check(Array.isArray(type.groups), 'type.groups must be an array');
  type.groups.forEach((group, groupIndex) => {
    onlyKeys(group, ['name', 'family', 'platforms', 'styles'], `type.groups[${groupIndex}]`);
    check(['sans', 'mono'].includes(group.family), `type.groups[${groupIndex}]: family must be sans or mono`);
    group.styles.forEach((style, index) => {
      const where = `type ${group.name} styles[${index}] ${style?.name ?? ''}`.trim();
      onlyKeys(style, ['name', 'fontSize', 'lineHeight', 'fontWeight', 'textStyle', 'design', 'usage', 'platforms'], where);
      check(typeof style.name === 'string' && NAME.test(style.name), `${where}: invalid name`);
      check(!typeNames.has(style.name), `${where}: duplicate type style "${style.name}"`);
      typeNames.add(style.name);
      check(typeof style.usage === 'string' && style.usage.trim(), `${where}: missing usage`);
      const platforms = platformsOf(style, group, where);
      check(WEIGHTS[style.fontWeight] || (platforms.web && !platforms.native && Number.isInteger(style.fontWeight)),
        `${where}: fontWeight must be one of ${Object.keys(WEIGHTS).join(', ')}`);
      const entry = {...style, family: group.family, where, ...platforms};
      if (platforms.web) {
        check(typeof style.fontSize === 'string' && /^\d+(\.\d+)?(em|rem|px)$/.test(style.fontSize), `${where}: web fontSize must be em, rem or px`);
        check(style.textStyle === undefined && style.design === undefined, `${where}: textStyle/design are native-only`);
        check(style.lineHeight === undefined || typeof style.lineHeight === 'number', `${where}: lineHeight must be a number`);
      }
      if (platforms.native) {
        check((style.textStyle === undefined) !== (style.fontSize === undefined), `${where}: native style needs exactly one of fontSize or textStyle`);
        if (style.fontSize !== undefined) entry.points = parseLength({value: style.fontSize, where, native: true});
        if (style.textStyle !== undefined) check(TEXT_STYLES.includes(style.textStyle), `${where}: unknown textStyle "${style.textStyle}"`);
        check(style.design === undefined || FONT_DESIGNS.includes(style.design), `${where}: unknown design "${style.design}"`);
        check(style.lineHeight === undefined, `${where}: native styles use the system line height`);
      }
      typeStyles.push(entry);
    });
  });

  return {defaults: color.defaults, themes: themeList, colorTokens, groups, typeStyles, families: type.families,
    defaultLight: color.defaults.light, glassAppearances};
}

function compileGlassAppearances(appearances) {
  onlyKeys(appearances, ['note', 'default', 'levels'], 'surface.appearances');
  check(Array.isArray(appearances.levels) && appearances.levels.length, 'surface.appearances.levels must be a non-empty array');
  const ids = new Set();
  appearances.levels.forEach((level, index) => {
    const where = `surface.appearances.levels[${index}]`;
    onlyKeys(level, ['id', 'name'], where);
    check(typeof level.id === 'string' && NAME.test(level.id), `${where}: invalid id "${level.id}"`);
    check(!ids.has(level.id), `${where}: duplicate glass appearance "${level.id}"`);
    check(typeof level.name === 'string' && level.name.trim(), `${where}: missing name`);
    ids.add(level.id);
  });
  check(ids.has(appearances.default), `surface.appearances.default: unknown glass appearance "${appearances.default}"`);
  return {levels: appearances.levels, default: appearances.default};
}

// MARK: CSS

function renderCSS(model) {
  const lightTheme = model.themes.find(theme => theme.id === model.defaultLight);
  const webColors = model.colorTokens.filter(token => token.web);
  const colorLines = theme => [`  color-scheme: ${theme.appearance};`,
    ...webColors.map(token => `  --${token.name}: ${theme.colors.get(token.name).css};`)];
  const root = [
    `  --font-sans: ${model.families.sans};`,
    `  --font-mono: ${model.families.mono};`,
    ...colorLines(lightTheme),
  ];
  for (const key of ['spacing', 'radius', 'layout', 'shadow', 'material', 'motion', 'easing', 'opacity']) {
    for (const token of model.groups[key]) if (token.web) root.push(`  --${token.name}: ${token.value};`);
  }
  for (const style of model.typeStyles.filter(style => style.web)) {
    const lineHeight = style.lineHeight ?? 'normal';
    const size = style.lineHeight === undefined ? style.fontSize : `${style.fontSize}/${lineHeight}`;
    root.push(`  --type-${style.name}: ${style.fontWeight} ${size} var(--font-${style.family});`,
      `  --type-${style.name}-size: ${style.fontSize};`,
      `  --type-${style.name}-line-height: ${lineHeight};`,
      `  --type-${style.name}-weight: ${style.fontWeight};`);
  }
  const blocks = [`/* ${HEADER} */`, `:root {\n${root.join('\n')}\n}`];
  for (const theme of model.themes) blocks.push(`[data-theme="${theme.id}"] {\n${colorLines(theme).join('\n')}\n}`);
  return blocks.join('\n') + '\n';
}

// MARK: Swift

function swiftString(value) { return JSON.stringify(value); }

function swiftColor(value) {
  if (value.kind === 'hex') return `.hex(0x${value.rgba.toString(16).padStart(8, '0').toUpperCase()})`;
  return value.alpha === 1 ? `.system(.${value.name})` : `.system(.${value.name}, opacity: ${swiftNumber(value.alpha)})`;
}

function docComment(usage, indent) {
  return `${indent}/// ${usage.replace(/\s+/g, ' ')}`;
}

function swiftEnumCases(tokens, group, indent) {
  return tokens.map(token => `${docComment(token.usage, indent)}\n${indent}case ${swiftName(token.name, group)} = ${swiftString(token.name)}`).join('\n');
}

function swiftSwitch(tokens, group, indent, body) {
  return tokens.map(token => `${indent}case .${swiftName(token.name, group).replace(/`/g, '')}: ${body(token)}`).join('\n');
}

function renderSwift(model) {
  const out = [`// ${HEADER}`, '', 'import SwiftUI', '', '/// Theme-independent native token values.', 'public enum DesignTokens {'];
  const constants = [
    ['spacing', 'Spacing', 'CGFloat', token => swiftNumber(token.number)],
    ['radius', 'Radius', 'CGFloat', token => swiftNumber(token.number)],
    ['layout', 'Layout', 'CGFloat', token => swiftNumber(token.number)],
    ['motion', 'Motion', 'TimeInterval', token => swiftNumber(token.seconds)],
    ['easing', 'Easing', 'UnitCurve', ({points: [x1, y1, x2, y2]}) =>
      `.bezier(startControlPoint: UnitPoint(x: ${x1}, y: ${y1}), endControlPoint: UnitPoint(x: ${x2}, y: ${y2}))`],
    ['opacity', 'Opacity', 'Double', token => swiftNumber(token.value)],
  ];
  constants.forEach(([key, container, type, value], index) => {
    if (index) out.push('');
    out.push(`    public enum ${container} {`);
    for (const token of model.groups[key].filter(t => t.native)) {
      out.push(docComment(token.usage, '        '), `        public static let ${swiftName(token.name, key)}: ${type} = ${value(token)}`);
    }
    out.push('    }');
  });
  out.push('}', '');

  const nativeColors = model.colorTokens.filter(token => token.native);
  out.push('/// Every native color token; resolve with `Theme.color(_:)`.',
    'public enum ColorToken: String, CaseIterable, Sendable {', swiftEnumCases(nativeColors, null, '    '), '}', '');

  const nativeTypes = model.typeStyles.filter(style => style.native);
  out.push('/// Native type styles; resolve with `Font.yahui(_:)`.',
    'public enum TypeToken: String, CaseIterable, Sendable {', swiftEnumCases(nativeTypes, null, '    '), '',
    '    public var style: TypeStyle {', '        switch self {',
    swiftSwitch(nativeTypes, null, '        ', style => {
      const args = [style.textStyle !== undefined ? `textStyle: .${style.textStyle}` : `size: ${swiftNumber(style.points)}`,
        `weight: .${WEIGHTS[style.fontWeight]}`];
      const design = style.design ?? (style.family === 'mono' ? 'monospaced' : undefined);
      if (design && design !== 'default') args.push(`design: .${design}`);
      return `TypeStyle(${args.join(', ')})`;
    }), '        }', '    }', '}', '');

  const shadows = model.groups.shadow.filter(token => token.native);
  out.push('/// Native shadows; apply with `.yahuiShadow(_:)`.',
    'public enum ShadowToken: String, CaseIterable, Sendable {', swiftEnumCases(shadows, 'shadow', '    '), '',
    '    public var style: ShadowStyle {', '        switch self {',
    swiftSwitch(shadows, 'shadow', '        ', token => {
      const v = token.value;
      return `ShadowStyle(color: .${swiftName(v.color)}, radius: ${swiftNumber(v.radius)}, x: ${swiftNumber(v.x)}, y: ${swiftNumber(v.y)})`;
    }), '        }', '    }', '}', '');

  const levels = model.glassAppearances.levels;
  out.push('/// Glass appearance levels (Settings › Appearance); per-level surfaces resolve with `SurfaceToken.style(_:)`.',
    'public enum GlassAppearance: String, CaseIterable, Identifiable, Sendable {',
    ...levels.map(level => `    case ${swiftName(level.id)} = ${swiftString(level.id)}`), '',
    `    public static let \`default\`: GlassAppearance = .${swiftName(model.glassAppearances.default)}`,
    '    public var id: Self { self }', '',
    '    /// The level\'s name in Settings.', '    public var name: String {', '        switch self {',
    ...levels.map(level => `        case .${swiftName(level.id).replace(/`/g, '')}: ${swiftString(level.name)}`),
    '        }', '    }', '}', '');

  const surfaceStyle = v => {
    if (v.material !== undefined) return `.material(.${v.material})`;
    const color = name => name === undefined ? 'nil' : `.${swiftName(name)}`;
    return `.glass(.${v.glass}, tint: ${color(v.tint)}, fill: ${color(v.fill)}, interactive: ${v.interactive === true})`;
  };
  const surfaces = model.groups.surface.filter(token => token.native);
  out.push('/// Native glass and material surfaces; apply with `.yahuiSurface(_:in:)`.',
    'public enum SurfaceToken: String, CaseIterable, Sendable {', swiftEnumCases(surfaces, 'surface', '    '), '',
    '    public func style(_ appearance: GlassAppearance) -> SurfaceStyle {', '        switch self {');
  for (const token of surfaces) {
    const name = swiftName(token.name, 'surface').replace(/`/g, '');
    if (token.styles.all) { out.push(`        case .${name}: ${surfaceStyle(token.styles.all)}`); continue; }
    out.push(`        case .${name}:`, '            switch appearance {',
      ...levels.map(level => `            case .${swiftName(level.id).replace(/`/g, '')}: ${surfaceStyle(token.styles[level.id])}`),
      '            }');
  }
  out.push('        }', '    }', '}', '');

  const nativeNames = nativeColors.map(token => token.name);
  out.push('extension Theme {',
    `    /// Theme used for the System preference in light appearance.`,
    `    public static let systemLightID = ${swiftString(model.defaults.light)}`,
    `    /// Theme used for the System preference in dark appearance.`,
    `    public static let systemDarkID = ${swiftString(model.defaults.dark)}`, '',
    '    /// Every theme, complete after base fallback, in file order.',
    '    public static let all: [Theme] = [');
  model.themes.forEach((theme, index) => {
    out.push(`        Theme(id: ${swiftString(theme.id)}, name: ${swiftString(theme.name)}, appearance: .${theme.appearance}, colors: [`);
    for (const name of nativeNames) out.push(`            .${swiftName(name)}: ${swiftColor(theme.colors.get(name))},`);
    out.push(`        ])${index === model.themes.length - 1 ? '' : ','}`);
  });
  out.push('    ]', '}');
  return out.join('\n') + '\n';
}

/** Pure render: tokens.json object -> {swift, css}. Throws TokenError when the file is invalid. */
export function render(tokens) {
  const model = compile(tokens);
  return {swift: renderSwift(model), css: renderCSS(model)};
}

export function renderFile(path = paths.tokens) {
  return render(JSON.parse(readFileSync(path, 'utf8')));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  try {
    const {swift} = renderFile();
    writeFileSync(paths.swift, swift);
    console.log(`wrote ${paths.swift}`);
  } catch (error) {
    if (!(error instanceof TokenError)) throw error;
    console.error(`tokens.json: ${error.message}`);
    process.exit(1);
  }
}
