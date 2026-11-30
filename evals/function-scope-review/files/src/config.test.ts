import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { ConfigError, loadConfig } from "./config.js";

function writeConfig(body: unknown): string {
  const dir = mkdtempSync(path.join(tmpdir(), "site-config-"));
  const file = path.join(dir, "site.config.json");
  writeFileSync(file, JSON.stringify(body));
  return file;
}

test("root resolves against the config file's folder", () => {
  const file = writeConfig({ root: "./public" });
  assert.equal(loadConfig(file).root, path.join(path.dirname(file), "public"));
});

test("a field of the wrong type is rejected", () => {
  const file = writeConfig({ root: "./public", port: "8080" });
  assert.throws(() => loadConfig(file), ConfigError);
});

test("a missing root is rejected", () => {
  const file = writeConfig({ port: 8080 });
  assert.throws(() => loadConfig(file), ConfigError);
});
