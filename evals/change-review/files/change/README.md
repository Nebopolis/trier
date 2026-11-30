# hookcast

hookcast sends events to webhook endpoints. It reads events from a file with one JSON object per line and posts each event to every endpoint in its config.

```
hookcast -config hookcast.json -events events.jsonl -failed failed.jsonl
hookcast -follow
```

With `-follow`, hookcast keeps reading the events file as other programs append to it, until you stop it with Ctrl-C.

## Config

```json
{
  "endpoints": [
    {"name": "billing", "url": "https://billing.example.com/hooks", "secret": "s3cr3t", "timeout_seconds": 5, "max_attempts": 5}
  ]
}
```

- `name`: shown in logs and in the failed file.
- `url`: an `http` or `https` URL.
- `secret`: the key for the request signature. Required.
- `timeout_seconds`: how long one request may take. Defaults to 10.
- `max_attempts`: how many times to send an event before it counts as failed. Defaults to 3. hookcast tries again after a network error or a 5xx status, waiting 0.5s, then 1s, then 2s, doubling up to 8s.

## Requests

Each request is a `POST` of the event as JSON. Two headers let the receiver check it:

- `Hookcast-Timestamp`: Unix seconds when the request was built.
- `Hookcast-Signature`: hex HMAC-SHA256, keyed by the endpoint's secret, of the timestamp, a `.`, and the body.

An endpoint accepts an event by answering with a 2xx status. An event that an endpoint does not accept is written to the failed file as `{"endpoint": <name>, "event": <event>}`, so you can send it again later.
