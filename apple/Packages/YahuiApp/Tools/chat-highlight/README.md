# Chat code highlighting

Run `npm ci` and `npm run build` here to rebuild the committed script and license
in `Sources/ChatHost/Resources/Chat/vendor/`. esbuild is a build dependency only;
the runtime bundle contains Highlight.js core and the 19 registered grammars.

Only explicit Markdown fence languages are highlighted. Aliases come from the
registered grammar. Missing, plain-text and unknown languages stay escaped text;
there is no detection or network lookup. Blocks above 32,768 UTF-16 code units also stay plain text
to bound work while rendering a streaming answer. Highlighted spans use Yahui's
existing theme palette, and copying retains the original code and language tag.
