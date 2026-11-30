# static-host

Serves a static site from a folder and accepts file uploads into a folder inside it. We run one instance per site, with preview instances for branch builds.

## Running

```
npm install
npm run build
npm start -- site.config.json
npm run check-config -- site.config.json
```

`check-config` prints what a config file resolves to, so you can check a deploy before it starts.

## Config

| Field | Meaning | Default |
|---|---|---|
| `root` | Folder to serve, relative to the config file. Required. | |
| `uploads` | Folder uploads are written to. Must be inside `root`. | `<root>/uploads` |
| `port` | Port to listen on. | `8080` |
| `maxUploadBytes` | Largest upload accepted. | `10000000` |
| `preview` | A preview instance. Previews send `no-cache` on every response. | `false` |
| `cache.maxAgeSeconds` | `max-age` for responses. `0` turns caching off. | `0` |
| `cache.immutablePrefixes` | URL prefixes served as immutable for a year. | `[]` |

## Uploads

`POST /upload?name=<file name>` with the file as the body. The response holds the URL path of the saved file.
