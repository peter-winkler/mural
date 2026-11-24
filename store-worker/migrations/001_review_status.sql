-- Existing deployments: run once before deploying the review-gated worker.
ALTER TABLE wallpapers ADD COLUMN status TEXT NOT NULL DEFAULT 'pending';
CREATE INDEX IF NOT EXISTS idx_wallpapers_status ON wallpapers(status);
