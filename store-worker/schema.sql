-- Mural Community Store — D1 schema
-- Apply with: wrangler d1 execute mural-store --file=schema.sql

CREATE TABLE IF NOT EXISTS wallpapers (
  id          TEXT    PRIMARY KEY,          -- UUID v4
  title       TEXT    NOT NULL,
  description TEXT    NOT NULL DEFAULT '',
  author_name TEXT    NOT NULL DEFAULT '',
  author_id   TEXT    NOT NULL DEFAULT '',  -- opaque author identifier
  type        TEXT    NOT NULL,             -- 'shader' | 'web'
  entry       TEXT    NOT NULL,             -- entry filename (e.g. main.glsl)
  tags        TEXT    NOT NULL DEFAULT '[]',-- JSON array of strings
  downloads   INTEGER NOT NULL DEFAULT 0,
  r2_key      TEXT    NOT NULL,             -- R2 object key for the zip archive
  preview_key TEXT,                         -- R2 object key for preview image
  status      TEXT    NOT NULL DEFAULT 'pending', -- pending | approved | rejected
  created_at  TEXT    NOT NULL DEFAULT (datetime('now')),
  updated_at  TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_wallpapers_type       ON wallpapers(type);
CREATE INDEX IF NOT EXISTS idx_wallpapers_created_at ON wallpapers(created_at);
CREATE INDEX IF NOT EXISTS idx_wallpapers_downloads  ON wallpapers(downloads);
CREATE INDEX IF NOT EXISTS idx_wallpapers_status     ON wallpapers(status);
