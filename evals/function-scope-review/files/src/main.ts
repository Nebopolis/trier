import { mkdirSync } from "node:fs";
import path from "node:path";

import { ConfigError, loadConfig } from "./config.js";
import { startServer } from "./server.js";

function main(argv: string[]): number {
  const configFile = argv[0] ?? "site.config.json";
  let config;
  try {
    config = loadConfig(configFile);
  } catch (err) {
    if (err instanceof ConfigError) {
      console.error(err.message);
      return 1;
    }
    throw err;
  }

  const uploadDir = path.resolve(config.uploads);
  if (!uploadDir.startsWith(config.root)) {
    console.error(`uploads folder ${uploadDir} must be inside ${config.root}`);
    return 1;
  }
  mkdirSync(uploadDir, { recursive: true });

  const caching = !config.preview && config.cache.maxAgeSeconds > 0;
  startServer(config, { uploadDir, caching });
  return 0;
}

process.exitCode = main(process.argv.slice(2));
