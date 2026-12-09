// The Yahui relay (docs/02-gateway/02.08-relay.md), deployed by the owner
// into their own Cloudflare account with Cloudflare's `cf` CLI:
//
//   npm ci                      (once: cf and the Wrangler bundler it uses)
//   cf auth login               (once, browser)
//   cf deploy --dry-run --secrets-file '<file Yahui shows>'
//   cf deploy --secrets-file '<file Yahui shows>'
//
// The secrets file holds only SHA-256 hashes of Yahui's relay credential.
import { bindings, defineConfig, exports } from "cf/config";

export default defineConfig({
	worker: {
		name: "yahui-relay",
		compatibilityDate: "2026-11-01",
		entrypoint: "src/index.js",
		// Served at yahui-relay.<account subdomain>.workers.dev.
		workersDev: true,
		env: {
			// Comma-separated SHA-256 of the accepted relay credentials.
			RELAY_TOKEN_SHA256: bindings.secret(),
		},
		exports: {
			// One SQLite-backed Durable Object class (the free plan allows
			// only these); the Worker reaches it as ctx.exports.Relay.
			Relay: exports.durableObject({ storage: "sqlite" }),
		},
	},
});
