# Health check

This page describes `/healthz`, the address Docker and Kubernetes can check to tell whether Soulbeet is up.

`GET /healthz` answers `200 ok` while Soulbeet serves requests and its database answers a query within 2 seconds, and `503 unavailable` otherwise. It needs no sign-in and checks neither slskd nor Navidrome (for authenticated backend, beets, and storage mount diagnostics, see **Settings > Config** or `GET /api/system/health`). Use the port you set in `PORT` if it is not `9765`.

## Docker Compose

The image has no shell, `curl` or `wget`, so a Docker health check makes the request with the image's Python, which exits with an error on a `503` or no answer. The shipped `compose.yaml` (and `docker-compose.dev.yml`) already includes this `healthcheck` block on the `soulbeet` service; copy it if you write a custom Compose file:

```yaml
    healthcheck:
      test: ["CMD", "/usr/bin/python3", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:9765/healthz', timeout=5)"]
      interval: 30s
      timeout: 10s
      retries: 3
      start_period: 1m
```

## Kubernetes

Probe it over HTTP:

```yaml
startupProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 5
  failureThreshold: 60 # up to 5 minutes for the first start
livenessProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 30
  timeoutSeconds: 5
  failureThreshold: 3
readinessProbe:
  httpGet:
    path: /healthz
    port: 9765
  periodSeconds: 10
  timeoutSeconds: 5
```

## Sonic Audio Analysis Runtime Diagnostics (`:full` image)

At startup, Soulbeet probes `/opt/sonic` (or the directory set in `SOULBEET_SONIC_DIR`) for `worker.py`, `models/discogs-effnet-bsdynamic-1.onnx`, Python `site-packages`, `python3`, and `ffmpeg`:

- **Client capability flag (`ServerCapabilities.sonic_analysis`):** Returned in `GET /api/client/bootstrap` (`capabilities.sonic_analysis: true` on `:full` builds when the runtime probe succeeds, `false` on `:light` / `:medium`).
- **Live indexer status (`GET /api/system/sonic`):** Authenticated endpoint returning `SonicIndexStatus` (`available`, `state` in `unavailable` / `idle` / `indexing` / `yielding` / `paused`, `analyzed_tracks`, `total_tracks`, `pending_tracks`, `failed_tracks`, `workers`, `paused`, `yield_reason`, `model_name`, `last_error`).
- **Admin control (`POST /api/system/sonic/control`):** Admin-only endpoint accepting Dioxus 0.7's parameter-wrapped JSON body (the outer `"action"` key is the server function parameter name): `{"action": {"action": "pause"}}`, `{"action": {"action": "resume"}}`, `{"action": {"action": "rescan"}}`, or `{"action": {"action": "set_workers", "workers": 2}}` (`workers` from `1` to `4`).
- **Web UI panel:** Admins can view live progress, yield status, errors, and controls under **Settings > Config > Sonic Audio Analysis**. See [endless.md](endless.md) for architecture details.
