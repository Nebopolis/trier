## Summary

`loadConfig` validates field types and resolves `root`, but returns `uploads` as raw text and leaves cache-enablement logic to callers. As a result, `src/main.ts` and `src/check.ts` resolve `uploads` against different base directories, validate path containment with bypassable string-prefix checks, and disagree on whether caching is active in preview mode.

Measured size: in scope, 142 code lines (`src/config.ts` 83, `src/main.ts` 32, `src/check.ts` 27) and 29 test lines (`src/config.test.ts`), ratio 0.20 (whole package: 284 code lines, 29 test lines).

## Action items

### 1. Callers resolve `config.uploads` separately against different base directories (the owner answers; validate input where it is read)
- Key: `uploads-path-resolved-by-callers`
- Evidence: `src/config.ts:13-14, 75` keeps `uploads` as raw text (defaulting to relative `"public/uploads"`), while `root` already resolves against the config file (`src/config.ts:70, 74`). `src/main.ts:20` resolves `config.uploads` against `process.cwd()`, whereas `src/check.ts:7` resolves it against the config file directory and never checks containment (`src/main.ts:21-24`). Inferred from code (Node `path.resolve` verified directly): running `npm start -- /srv/site/site.config.json` from `/tmp` resolves uploads to `/tmp/public/uploads` and exits 1, while `check-config` on the same file prints `/srv/site/public/uploads` and exits 0.
- Goal: `loadConfig` resolves `uploads` once against the config file directory and rejects paths outside `root`, returning a validated absolute path. Done when: `Config.uploads` holds an absolute path, `src/main.ts` and `src/check.ts` contain no `path.resolve` or containment check, and a test in `src/config.test.ts` rejects `uploads` outside `root` with `ConfigError`.
- Proposed shape: Resolve `uploads` in `loadConfig` (defaulting to `path.join(root, "uploads")`) and throw `ConfigError` when outside `root` (Proportion: single package with three readers, plain field suffices). Proposed.
- Size: code +4-6/-6-7, tests +4-6/-0, docs +0/-0. Sites: `src/config.ts:70-78`, `src/main.ts:20-24`, `src/check.ts:7`, `src/config.test.ts`. Compared with: none alike. Depends on: `path-containment-by-prefix`.

### 2. Directory containment is checked by `startsWith` string prefix (one rule, one home; validate input where it is read)
- Key: `path-containment-by-prefix`
- Evidence: `src/main.ts:21` tests `uploadDir.startsWith(config.root)` and `src/uploads.ts:24` (outside scope, same shape) tests `target.startsWith(uploadDir)`, whereas `src/server.ts:63-66` uses `path.relative`. Observed with Node's `path` module: `"/srv/site/public-files"` starts with `"/srv/site/public"`, and resolving `"../uploads.html"` from `"/srv/site/public/uploads"` yields `"/srv/site/public/uploads.html"`, which starts with `"/srv/site/public/uploads"`. Inferred for the server: `"uploads": "./public-files"` writes outside `root`, and `POST /upload?name=../uploads.html` overwrites `/srv/site/public/uploads.html` from an unauthenticated query parameter.
- Goal: One helper answers directory containment across the package. Done when: no `startsWith` filesystem path check remains in `src/`, and `POST /upload?name=../uploads.html` returns 400.
- Proposed shape: Extract a free function `isInside(dir, target)` from the `path.relative` check in `src/server.ts:64-65`, and call it in `loadConfig`, `saveUpload`, and `resolveStatic`. Proposed.
- Size: code +5-7/-4-6, tests +4-6/-0, docs +0/-0. Sites: `src/main.ts:21`, `src/uploads.ts:22-26`, `src/server.ts:63-66`, `src/config.test.ts`. Compared with: none alike.

### 3. `main.ts` and `check.ts` compute cache status separately and disagree when `preview` is true (the owner answers; one enum states the state)
- Key: `caching-computed-twice`
- Evidence: `src/main.ts:27` computes `!config.preview && config.cache.maxAgeSeconds > 0`, while `src/check.ts:8` computes `config.cache.maxAgeSeconds > 0` and ignores `preview`. `src/server.ts:76-81` then reads both `options.caching` and raw `config.cache` fields. Inferred: with `"preview": true` and `"cache": {"maxAgeSeconds": 3600}`, `check-config` prints `caching: on, max-age 3600s` while the server sends `no-cache` on every response.
- Goal: `Config` provides a single cache policy used by both `startServer` and `describeConfig`. Done when: `ServeOptions` (`src/server.ts:8-11`) is removed, `startServer` accepts `Config` directly, and neither `src/main.ts` nor `src/check.ts` combines `preview` with `maxAgeSeconds`.
- Proposed shape: Fold `preview` and `cache.maxAgeSeconds` into one cache policy field or discriminated union (`{ kind: "off" } | { kind: "on", maxAgeSeconds, immutablePrefixes }`) in `loadConfig`. Proposed.
- Size: code +5-8/-8-10, tests +4-6/-0, docs +0/-0. Sites: `src/config.ts:15-22, 60-80`, `src/main.ts:26-29`, `src/check.ts:8-12`, `src/server.ts:8-11, 76-81`, `src/config.test.ts`. Compared with: none alike. Depends on: `uploads-path-resolved-by-callers`.

### 4. `loadConfig` ignores unknown keys and silently applies defaults on typos (validate input where it is read; no silent default)
- Key: `unknown-config-keys-ignored`
- Evidence: `src/config.ts:65-81` reads known properties from the top-level object and `cache` without rejecting unrecognized keys. Inferred: `"maxUploadByte": 50000000` silently falls back to the 10 MB limit, and `"cache": {"maxAge": 3600}` silently disables caching.
- Goal: Reject unknown top-level and `cache` keys during config loading. Done when: `loadConfig` throws `ConfigError` naming any unrecognized key.
- Proposed shape: Validate `Object.keys` of the root object and `cache` against their allowed key sets in `loadConfig`. Proposed.
- Size: code +6-8/-0, tests +4-6/-0, docs +0/-0. Sites: `src/config.ts:65-81`, `src/config.test.ts`. Compared with: none alike.

## Known limits
- `optional<T>` (`src/config.ts:36-46`) does not link its type parameter `T` to its runtime `typeof` tag (`optional<number>(..., "string")` compiles), though all 7 calls sit in one function inspectable at a glance: 6–8 code lines.

## Not checked
- The TypeScript build and test suite were not executed; path behavior was verified directly against Node's `path` module.
- `src/server.ts` and `src/uploads.ts` were reviewed only where they consume `Config` or `uploadDir` (note: `POST /upload` has no authentication and overwrites existing files).
