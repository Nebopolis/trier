import path from "node:path";

import { ConfigError, loadConfig } from "./config.js";

export function describeConfig(file: string): string[] {
  const config = loadConfig(file);
  const uploads = path.resolve(path.dirname(file), config.uploads);
  const caching = config.cache.maxAgeSeconds > 0;
  return [
    `root:        ${config.root}`,
    `uploads:     ${uploads}`,
    `port:        ${config.port}`,
    `max upload:  ${(config.maxUploadBytes / 1_000_000).toFixed(1)} MB`,
    `mode:        ${config.preview ? "preview" : "production"}`,
    `caching:     ${caching ? `on, max-age ${config.cache.maxAgeSeconds}s` : "off"}`,
    `immutable:   ${config.cache.immutablePrefixes.join(", ") || "none"}`,
  ];
}

const file = process.argv[2] ?? "site.config.json";
try {
  console.log(describeConfig(file).join("\n"));
} catch (err) {
  if (!(err instanceof ConfigError)) throw err;
  console.error(err.message);
  process.exitCode = 1;
}
