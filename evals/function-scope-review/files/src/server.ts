import { createReadStream, statSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import path from "node:path";

import type { Config } from "./config.js";
import { saveUpload, UploadError } from "./uploads.js";

export interface ServeOptions {
  uploadDir: string;
  caching: boolean;
}

const CONTENT_TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css",
  ".js": "text/javascript",
  ".json": "application/json",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".svg": "image/svg+xml",
};

export function startServer(config: Config, options: ServeOptions): Server {
  const server = createServer((req, res) => {
    handle(config, options, req, res).catch((err) => {
      console.error(err);
      if (!res.headersSent) res.writeHead(500);
      res.end();
    });
  });
  server.listen(config.port, () => console.log(`serving ${config.root} on :${config.port}`));
  return server;
}

async function handle(config: Config, options: ServeOptions, req: IncomingMessage, res: ServerResponse) {
  const url = new URL(req.url ?? "/", "http://localhost");
  if (req.method === "POST" && url.pathname === "/upload") {
    await handleUpload(config, options, url, req, res);
    return;
  }
  if (req.method !== "GET" && req.method !== "HEAD") {
    res.writeHead(405).end();
    return;
  }
  const file = resolveStatic(config.root, decodeURIComponent(url.pathname));
  if (file === null) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, {
    "content-type": CONTENT_TYPES[path.extname(file)] ?? "application/octet-stream",
    "cache-control": cacheControl(config, options, url.pathname),
  });
  if (req.method === "HEAD") {
    res.end();
    return;
  }
  createReadStream(file).pipe(res);
}

/** Maps a URL path to a file under root, or null when there is none. */
export function resolveStatic(root: string, urlPath: string): string | null {
  const resolved = path.resolve(root, "." + urlPath);
  const relative = path.relative(root, resolved);
  if (relative === ".." || relative.startsWith(".." + path.sep) || path.isAbsolute(relative)) {
    return null;
  }
  const file = urlPath.endsWith("/") ? path.join(resolved, "index.html") : resolved;
  try {
    return statSync(file).isFile() ? file : null;
  } catch {
    return null;
  }
}

function cacheControl(config: Config, options: ServeOptions, urlPath: string): string {
  if (!options.caching) return "no-cache";
  if (config.cache.immutablePrefixes.some((prefix) => urlPath.startsWith(prefix))) {
    return "public, max-age=31536000, immutable";
  }
  return `public, max-age=${config.cache.maxAgeSeconds}`;
}

async function handleUpload(
  config: Config,
  options: ServeOptions,
  url: URL,
  req: IncomingMessage,
  res: ServerResponse,
) {
  const name = url.searchParams.get("name");
  if (!name) {
    res.writeHead(400).end("missing name");
    return;
  }
  try {
    const saved = await saveUpload(options.uploadDir, name, req, config.maxUploadBytes);
    const urlPath = "/" + path.relative(config.root, saved).split(path.sep).join("/");
    res.writeHead(201, { "content-type": "application/json" }).end(JSON.stringify({ path: urlPath }));
  } catch (err) {
    if (!(err instanceof UploadError)) throw err;
    res.writeHead(err.status).end(err.message);
  }
}
