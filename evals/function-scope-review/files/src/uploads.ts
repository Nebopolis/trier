import { createWriteStream } from "node:fs";
import path from "node:path";
import { Transform, type Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

export class UploadError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = "UploadError";
  }
}

/** Writes an upload body to `name` in the upload folder and returns the saved path. */
export async function saveUpload(
  uploadDir: string,
  name: string,
  body: Readable,
  maxBytes: number,
): Promise<string> {
  const target = path.join(uploadDir, name);
  if (!target.startsWith(uploadDir)) {
    throw new UploadError(400, "bad file name");
  }

  let size = 0;
  const limit = new Transform({
    transform(chunk: Buffer, _encoding, done) {
      size += chunk.length;
      if (size > maxBytes) done(new UploadError(413, "upload too large"));
      else done(null, chunk);
    },
  });
  await pipeline(body, limit, createWriteStream(target));
  return target;
}
