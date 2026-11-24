# Mural Store Worker

Community-store Cloudflare Worker backed by D1 and R2.

## Publishing security

`POST /v1/wallpapers` requires `Authorization: Bearer <publisher token>`. Configure the `PUBLISH_TOKENS` secret with comma-separated SHA-256 hex digests, never raw tokens:

```sh
printf %s "$TOKEN" | sha256sum
wrangler secret put PUBLISH_TOKENS
```

Set `PUBLISH_ORIGIN` when browser-based publishing is required; write-route CORS is enabled only for that exact origin. Requests with a different `Origin` are rejected. Server-to-server publishers may omit `Origin`.

Archives are limited to 50 MiB and must be ZIP files with an unencrypted `mural.json` at the archive root. Previews are limited to 5 MiB. New submissions are stored with `status = 'pending'`; public list, detail, preview, and download routes expose only `approved` items. Reviewers approve after scanning with:

```sql
UPDATE wallpapers SET status = 'approved', updated_at = datetime('now') WHERE id = ?;
```

## Database migration

For a new D1 database, apply `schema.sql`. Existing deployments must first apply `migrations/001_review_status.sql` once, then deploy the worker.
