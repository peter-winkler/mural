/**
 * Mural Community Store — Cloudflare Worker
 *
 * REST API for browsing, downloading, and publishing Mural native wallpapers.
 * Data is stored in D1 (SQLite); zip archives in R2.
 *
 * Endpoints:
 *   GET  /v1/wallpapers            List/search wallpapers
 *   GET  /v1/wallpapers/:id        Get wallpaper details
 *   GET  /v1/wallpapers/:id/dl     Redirect to presigned R2 download URL
 *   POST /v1/wallpapers            Publish a wallpaper (multipart/form-data)
 */

export interface Env {
  DB: D1Database;
  BUCKET: R2Bucket;
}

// ── Types ──────────────────────────────────────────────────────────────────

interface StoreWallpaper {
  id: string;
  title: string;
  description: string;
  author_name: string;
  author_id: string;
  type: "shader" | "web";
  entry: string;
  tags: string[];
  downloads: number;
  preview_url: string | null;
  created_at: string;
}

// ── Helpers ────────────────────────────────────────────────────────────────

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "Content-Type": "application/json",
      "Access-Control-Allow-Origin": "*",
    },
  });
}

function error(message: string, status = 400): Response {
  return json({ error: message }, status);
}

function randomId(): string {
  // UUID v4 using crypto.randomUUID() available in Workers runtime
  return crypto.randomUUID();
}

async function rowToWallpaper(
  row: Record<string, unknown>,
  bucket: R2Bucket,
  includePreview = true
): Promise<StoreWallpaper> {
  let preview_url: string | null = null;
  if (includePreview && row.preview_key) {
    // Generate a 1-hour presigned URL for the preview image
    const obj = await bucket.get(row.preview_key as string);
    if (obj) {
      // R2 doesn't support presigned URLs directly in Workers yet.
      // Return a /v1/wallpapers/:id/preview endpoint URL instead.
      preview_url = `/v1/wallpapers/${row.id}/preview`;
    }
  }

  return {
    id: row.id as string,
    title: row.title as string,
    description: row.description as string,
    author_name: row.author_name as string,
    author_id: row.author_id as string,
    type: row.type as "shader" | "web",
    entry: row.entry as string,
    tags: JSON.parse((row.tags as string) || "[]"),
    downloads: row.downloads as number,
    preview_url,
    created_at: row.created_at as string,
  };
}

// ── Route handlers ─────────────────────────────────────────────────────────

async function listWallpapers(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  const q = url.searchParams.get("q") || "";
  const type = url.searchParams.get("type") || "";
  const sort = url.searchParams.get("sort") || "newest"; // newest | popular
  const limit = Math.min(parseInt(url.searchParams.get("limit") || "24"), 100);
  const offset = parseInt(url.searchParams.get("offset") || "0");

  let query = "SELECT * FROM wallpapers";
  const params: unknown[] = [];
  const conditions: string[] = [];

  if (q) {
    conditions.push("(title LIKE ? OR description LIKE ? OR author_name LIKE ?)");
    const like = `%${q}%`;
    params.push(like, like, like);
  }
  if (type === "shader" || type === "web") {
    conditions.push("type = ?");
    params.push(type);
  }
  if (conditions.length > 0) {
    query += " WHERE " + conditions.join(" AND ");
  }

  const orderBy = sort === "popular" ? "downloads DESC" : "created_at DESC";
  query += ` ORDER BY ${orderBy} LIMIT ? OFFSET ?`;
  params.push(limit, offset);

  const { results } = await env.DB.prepare(query)
    .bind(...params)
    .all();

  const wallpapers = await Promise.all(
    (results || []).map((row) => rowToWallpaper(row as Record<string, unknown>, env.BUCKET))
  );

  return json({ wallpapers, limit, offset });
}

async function getWallpaper(id: string, env: Env): Promise<Response> {
  const row = await env.DB.prepare("SELECT * FROM wallpapers WHERE id = ?")
    .bind(id)
    .first();

  if (!row) return error("Wallpaper not found", 404);
  const wallpaper = await rowToWallpaper(row as Record<string, unknown>, env.BUCKET);
  return json(wallpaper);
}

async function downloadWallpaper(id: string, env: Env): Promise<Response> {
  const row = await env.DB.prepare(
    "SELECT r2_key FROM wallpapers WHERE id = ?"
  )
    .bind(id)
    .first() as { r2_key: string } | null;

  if (!row) return error("Wallpaper not found", 404);

  const obj = await env.BUCKET.get(row.r2_key);
  if (!obj) return error("Archive not found in storage", 404);

  // Increment download counter (fire-and-forget)
  env.DB.prepare("UPDATE wallpapers SET downloads = downloads + 1 WHERE id = ?")
    .bind(id)
    .run()
    .catch(() => {});

  return new Response(obj.body, {
    headers: {
      "Content-Type": "application/zip",
      "Content-Disposition": `attachment; filename="${id}.zip"`,
      "Access-Control-Allow-Origin": "*",
    },
  });
}

async function previewWallpaper(id: string, env: Env): Promise<Response> {
  const row = await env.DB.prepare(
    "SELECT preview_key FROM wallpapers WHERE id = ?"
  )
    .bind(id)
    .first() as { preview_key: string | null } | null;

  if (!row || !row.preview_key) return error("Preview not found", 404);

  const obj = await env.BUCKET.get(row.preview_key);
  if (!obj) return error("Preview image not found in storage", 404);

  return new Response(obj.body, {
    headers: {
      "Content-Type": obj.httpMetadata?.contentType || "image/png",
      "Access-Control-Allow-Origin": "*",
      "Cache-Control": "public, max-age=3600",
    },
  });
}

async function publishWallpaper(request: Request, env: Env): Promise<Response> {
  const contentType = request.headers.get("Content-Type") || "";
  if (!contentType.includes("multipart/form-data")) {
    return error("Expected multipart/form-data");
  }

  let form: FormData;
  try {
    form = await request.formData();
  } catch {
    return error("Failed to parse form data");
  }

  const title = (form.get("title") as string | null)?.trim();
  const description = (form.get("description") as string | null)?.trim() || "";
  const author_name = (form.get("author_name") as string | null)?.trim() || "Anonymous";
  const author_id = (form.get("author_id") as string | null)?.trim() || "";
  const type = (form.get("type") as string | null)?.trim() as "shader" | "web" | undefined;
  const entry = (form.get("entry") as string | null)?.trim();
  const tagsRaw = (form.get("tags") as string | null)?.trim() || "[]";
  const archive = form.get("archive") as File | null;
  const preview = form.get("preview") as File | null;

  if (!title) return error("title is required");
  if (!type || (type !== "shader" && type !== "web")) return error("type must be 'shader' or 'web'");
  if (!entry) return error("entry is required");
  if (!archive) return error("archive (zip) is required");

  let tags: string[] = [];
  try {
    tags = JSON.parse(tagsRaw);
    if (!Array.isArray(tags)) tags = [];
  } catch {
    tags = [];
  }

  const id = randomId();
  const r2Key = `wallpapers/${id}.zip`;

  // Upload archive
  await env.BUCKET.put(r2Key, archive.stream(), {
    httpMetadata: { contentType: "application/zip" },
  });

  // Upload preview if provided
  let previewKey: string | null = null;
  if (preview && preview.size > 0) {
    previewKey = `previews/${id}.${preview.name.split(".").pop() || "png"}`;
    await env.BUCKET.put(previewKey, preview.stream(), {
      httpMetadata: { contentType: preview.type || "image/png" },
    });
  }

  await env.DB.prepare(
    `INSERT INTO wallpapers (id, title, description, author_name, author_id, type, entry, tags, r2_key, preview_key)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`
  )
    .bind(
      id,
      title,
      description,
      author_name,
      author_id,
      type,
      entry,
      JSON.stringify(tags),
      r2Key,
      previewKey
    )
    .run();

  return json({ id, message: "Published successfully" }, 201);
}

// ── Router ─────────────────────────────────────────────────────────────────

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    // CORS preflight
    if (method === "OPTIONS") {
      return new Response(null, {
        headers: {
          "Access-Control-Allow-Origin": "*",
          "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
          "Access-Control-Allow-Headers": "Content-Type",
        },
      });
    }

    // Route matching
    const wallpaperIdMatch = path.match(/^\/v1\/wallpapers\/([^/]+)$/);
    const wallpaperDlMatch = path.match(/^\/v1\/wallpapers\/([^/]+)\/dl$/);
    const wallpaperPreviewMatch = path.match(/^\/v1\/wallpapers\/([^/]+)\/preview$/);

    if (path === "/v1/wallpapers" && method === "GET") {
      return listWallpapers(request, env);
    }
    if (path === "/v1/wallpapers" && method === "POST") {
      return publishWallpaper(request, env);
    }
    if (wallpaperIdMatch && method === "GET") {
      return getWallpaper(wallpaperIdMatch[1], env);
    }
    if (wallpaperDlMatch && method === "GET") {
      return downloadWallpaper(wallpaperDlMatch[1], env);
    }
    if (wallpaperPreviewMatch && method === "GET") {
      return previewWallpaper(wallpaperPreviewMatch[1], env);
    }

    return error("Not found", 404);
  },
};
