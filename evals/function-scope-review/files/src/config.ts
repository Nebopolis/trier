import { readFileSync } from "node:fs";
import path from "node:path";

export interface CacheSettings {
  maxAgeSeconds: number;
  immutablePrefixes: string[];
}

export interface Config {
  port: number;
  /** Absolute path of the folder to serve. */
  root: string;
  /** Upload folder, as written in the config file. */
  uploads: string;
  maxUploadBytes: number;
  preview: boolean;
  cache: CacheSettings;
}

export class ConfigError extends Error {
  constructor(file: string, message: string) {
    super(`${file}: ${message}`);
    this.name = "ConfigError";
  }
}

type Fields = Record<string, unknown>;

function asObject(file: string, value: unknown, what: string): Fields {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new ConfigError(file, `${what} must be an object`);
  }
  return value as Fields;
}

function optional<T extends string | number | boolean>(
  file: string,
  fields: Fields,
  key: string,
  type: "string" | "number" | "boolean",
): T | undefined {
  const value = fields[key];
  if (value === undefined) return undefined;
  if (typeof value !== type) throw new ConfigError(file, `${key} must be a ${type}`);
  return value as T;
}

function optionalStrings(file: string, fields: Fields, key: string): string[] | undefined {
  const value = fields[key];
  if (value === undefined) return undefined;
  if (!Array.isArray(value) || !value.every((v) => typeof v === "string")) {
    throw new ConfigError(file, `${key} must be a list of strings`);
  }
  return value;
}

/** Reads and checks a site config file. Relative paths are taken from the config file's folder. */
export function loadConfig(file: string): Config {
  let raw: unknown;
  try {
    raw = JSON.parse(readFileSync(file, "utf8"));
  } catch (err) {
    throw new ConfigError(file, `cannot read config: ${(err as Error).message}`);
  }
  const fields = asObject(file, raw, "config");
  const cache = asObject(file, fields.cache ?? {}, "cache");

  const root = optional<string>(file, fields, "root", "string");
  if (root === undefined) throw new ConfigError(file, "root is required");
  const dir = path.dirname(path.resolve(file));

  return {
    port: optional<number>(file, fields, "port", "number") ?? 8080,
    root: path.resolve(dir, root),
    uploads: optional<string>(file, fields, "uploads", "string") ?? path.join(root, "uploads"),
    maxUploadBytes: optional<number>(file, fields, "maxUploadBytes", "number") ?? 10_000_000,
    preview: optional<boolean>(file, fields, "preview", "boolean") ?? false,
    cache: {
      maxAgeSeconds: optional<number>(file, cache, "maxAgeSeconds", "number") ?? 0,
      immutablePrefixes: optionalStrings(file, cache, "immutablePrefixes") ?? [],
    },
  };
}
