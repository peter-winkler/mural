/** Mural Community Store API. Published archives require review before exposure. */
export interface Env {
  DB: D1Database;
  BUCKET: R2Bucket;
  /** Comma-separated SHA-256 (hex) hashes of publisher bearer tokens. */
  PUBLISH_TOKENS: string;
  /** Optional browser origin allowed to submit publish requests. */
  PUBLISH_ORIGIN?: string;
}

const MAX_ARCHIVE_BYTES = 50 * 1024 * 1024;
const MAX_PREVIEW_BYTES = 5 * 1024 * 1024;

interface StoreWallpaper {
  id: string; title: string; description: string; author_name: string; author_id: string;
  type: "shader" | "web"; entry: string; tags: string[]; downloads: number;
  preview_url: string | null; created_at: string;
}

function cors(request: Request, env: Env, write = false): HeadersInit {
  const origin = request.headers.get("Origin");
  // Reads remain public; browser writes are only CORS-enabled for the configured origin.
  if (!write) return { "Access-Control-Allow-Origin": "*" };
  return origin && env.PUBLISH_ORIGIN === origin ? { "Access-Control-Allow-Origin": origin, "Vary": "Origin" } : {};
}
function json(data: unknown, request: Request, env: Env, status = 200, write = false): Response {
  return new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json", ...cors(request, env, write) } });
}
function error(message: string, request: Request, env: Env, status = 400, write = false): Response {
  return json({ error: message }, request, env, status, write);
}
function randomId(): string { return crypto.randomUUID(); }

function constantTimeEqual(a: string, b: string): boolean {
  let mismatch = a.length ^ b.length;
  const len = Math.max(a.length, b.length);
  for (let i = 0; i < len; i++) mismatch |= (a.charCodeAt(i) || 0) ^ (b.charCodeAt(i) || 0);
  return mismatch === 0;
}
async function sha256Hex(value: string): Promise<string> {
  const bytes = new TextEncoder().encode(value);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}
async function authorized(request: Request, env: Env): Promise<boolean> {
  const token = request.headers.get("Authorization")?.match(/^Bearer\s+(.+)$/i)?.[1];
  if (!token || !env.PUBLISH_TOKENS) return false;
  const digest = await sha256Hex(token);
  return env.PUBLISH_TOKENS.split(",").map((h) => h.trim().toLowerCase()).filter(Boolean)
    .some((expected) => constantTimeEqual(digest, expected));
}

/** Minimal ZIP central-directory validation: require a non-encrypted root mural.json. */
function hasRootMuralManifest(bytes: ArrayBuffer): boolean {
  const view = new DataView(bytes);
  for (let i = 0; i + 46 <= view.byteLength; i++) {
    if (view.getUint32(i, true) !== 0x02014b50) continue;
    const flags = view.getUint16(i + 8, true);
    const nameLength = view.getUint16(i + 28, true);
    const extraLength = view.getUint16(i + 30, true);
    const commentLength = view.getUint16(i + 32, true);
    if (i + 46 + nameLength > view.byteLength) return false;
    const name = new TextDecoder().decode(new Uint8Array(bytes, i + 46, nameLength));
    if (name === "mural.json" && (flags & 1) === 0) return true;
    i += 46 + nameLength + extraLength + commentLength - 1;
  }
  return false;
}

async function rowToWallpaper(row: Record<string, unknown>, bucket: R2Bucket): Promise<StoreWallpaper> {
  let preview_url: string | null = null;
  if (row.preview_key && await bucket.head(row.preview_key as string)) preview_url = `/v1/wallpapers/${row.id}/preview`;
  return { id: row.id as string, title: row.title as string, description: row.description as string,
    author_name: row.author_name as string, author_id: row.author_id as string, type: row.type as "shader" | "web",
    entry: row.entry as string, tags: JSON.parse((row.tags as string) || "[]"), downloads: row.downloads as number,
    preview_url, created_at: row.created_at as string };
}

async function listWallpapers(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url), q = url.searchParams.get("q") || "", type = url.searchParams.get("type") || "";
  const limit = Math.min(Math.max(parseInt(url.searchParams.get("limit") || "24") || 24, 1), 100);
  const offset = Math.max(parseInt(url.searchParams.get("offset") || "0") || 0, 0);
  const conditions = ["status = 'approved'"]; const params: unknown[] = [];
  if (q) { conditions.push("(title LIKE ? OR description LIKE ? OR author_name LIKE ?)"); const like = `%${q}%`; params.push(like, like, like); }
  if (type === "shader" || type === "web") { conditions.push("type = ?"); params.push(type); }
  const orderBy = url.searchParams.get("sort") === "popular" ? "downloads DESC" : "created_at DESC";
  const { results } = await env.DB.prepare(`SELECT * FROM wallpapers WHERE ${conditions.join(" AND ")} ORDER BY ${orderBy} LIMIT ? OFFSET ?`).bind(...params, limit, offset).all();
  return json({ wallpapers: await Promise.all((results || []).map((r) => rowToWallpaper(r as Record<string, unknown>, env.BUCKET))), limit, offset }, request, env);
}
async function getWallpaper(id: string, request: Request, env: Env): Promise<Response> {
  const row = await env.DB.prepare("SELECT * FROM wallpapers WHERE id = ? AND status = 'approved'").bind(id).first();
  return row ? json(await rowToWallpaper(row as Record<string, unknown>, env.BUCKET), request, env) : error("Wallpaper not found", request, env, 404);
}
async function downloadWallpaper(id: string, request: Request, env: Env): Promise<Response> {
  const row = await env.DB.prepare("SELECT r2_key FROM wallpapers WHERE id = ? AND status = 'approved'").bind(id).first() as { r2_key: string } | null;
  if (!row) return error("Wallpaper not found", request, env, 404);
  const obj = await env.BUCKET.get(row.r2_key); if (!obj) return error("Archive not found in storage", request, env, 404);
  env.DB.prepare("UPDATE wallpapers SET downloads = downloads + 1 WHERE id = ?").bind(id).run().catch(() => {});
  return new Response(obj.body, { headers: { "Content-Type": "application/zip", "Content-Disposition": `attachment; filename="${id}.zip"`, ...cors(request, env) } });
}
async function previewWallpaper(id: string, request: Request, env: Env): Promise<Response> {
  const row = await env.DB.prepare("SELECT preview_key FROM wallpapers WHERE id = ? AND status = 'approved'").bind(id).first() as { preview_key: string | null } | null;
  if (!row?.preview_key) return error("Preview not found", request, env, 404);
  const obj = await env.BUCKET.get(row.preview_key); if (!obj) return error("Preview image not found in storage", request, env, 404);
  return new Response(obj.body, { headers: { "Content-Type": obj.httpMetadata?.contentType || "image/png", "Cache-Control": "public, max-age=3600", ...cors(request, env) } });
}

async function publishWallpaper(request: Request, env: Env): Promise<Response> {
  if (!await authorized(request, env)) return error("Unauthorized", request, env, 401, true);
  if (request.headers.get("Origin") && request.headers.get("Origin") !== env.PUBLISH_ORIGIN) return error("Origin not allowed", request, env, 403, true);
  const declaredLength = Number(request.headers.get("Content-Length") || 0);
  if (declaredLength > MAX_ARCHIVE_BYTES + MAX_PREVIEW_BYTES + 64 * 1024) return error("Upload too large", request, env, 413, true);
  if (!request.headers.get("Content-Type")?.includes("multipart/form-data")) return error("Expected multipart/form-data", request, env, 415, true);
  let form: FormData; try { form = await request.formData(); } catch { return error("Failed to parse form data", request, env, 400, true); }
  const title = (form.get("title") as string | null)?.trim(), description = (form.get("description") as string | null)?.trim() || "";
  const author_name = (form.get("author_name") as string | null)?.trim() || "Anonymous", author_id = (form.get("author_id") as string | null)?.trim() || "";
  const type = (form.get("type") as string | null)?.trim(), entry = (form.get("entry") as string | null)?.trim(), archive = form.get("archive") as unknown as File | string | null;
  const preview = form.get("preview") as unknown as File | string | null, tagsRaw = (form.get("tags") as string | null)?.trim() || "[]";
  if (!title || !entry || !archive || !(archive instanceof File)) return error("title, entry, and archive are required", request, env, 400, true);
  if (type !== "shader" && type !== "web") return error("type must be 'shader' or 'web'", request, env, 400, true);
  if (archive.size === 0 || archive.size > MAX_ARCHIVE_BYTES || !archive.name.toLowerCase().endsWith(".zip")) return error("archive must be a ZIP no larger than 50 MiB", request, env, 400, true);
  const archiveBytes = await archive.arrayBuffer();
  if (!hasRootMuralManifest(archiveBytes)) return error("archive must be a ZIP containing an unencrypted root mural.json", request, env, 400, true);
  if (preview instanceof File && preview.size > MAX_PREVIEW_BYTES) return error("preview exceeds 5 MiB", request, env, 400, true);
  let tags: string[] = []; try { const parsed: unknown = JSON.parse(tagsRaw); if (Array.isArray(parsed) && parsed.every((t) => typeof t === "string")) tags = parsed; } catch { /* invalid tags become empty */ }
  const id = randomId(), r2Key = `wallpapers/${id}.zip`;
  await env.BUCKET.put(r2Key, archiveBytes, { httpMetadata: { contentType: "application/zip" } });
  let previewKey: string | null = null;
  if (preview instanceof File && preview.size) { previewKey = `previews/${id}.${(/^[a-z0-9]{1,5}$/i.exec(preview.name.split(".").pop() || "") ?? ["png"])[0].toLowerCase()}`; await env.BUCKET.put(previewKey, preview.stream(), { httpMetadata: { contentType: preview.type || "image/png" } }); }
  await env.DB.prepare("INSERT INTO wallpapers (id, title, description, author_name, author_id, type, entry, tags, r2_key, preview_key, status) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending')").bind(id, title, description, author_name, author_id, type, entry, JSON.stringify(tags), r2Key, previewKey).run();
  return json({ id, status: "pending", message: "Submitted for review" }, request, env, 201, true);
}

export default { async fetch(request: Request, env: Env): Promise<Response> {
  const path = new URL(request.url).pathname, method = request.method.toUpperCase();
  if (method === "OPTIONS") { const write = path === "/v1/wallpapers"; return new Response(null, { headers: { ...cors(request, env, write), "Access-Control-Allow-Methods": write ? "POST, OPTIONS" : "GET, OPTIONS", "Access-Control-Allow-Headers": "Authorization, Content-Type" } }); }
  const item = path.match(/^\/v1\/wallpapers\/([^/]+)$/), dl = path.match(/^\/v1\/wallpapers\/([^/]+)\/dl$/), preview = path.match(/^\/v1\/wallpapers\/([^/]+)\/preview$/);
  if (path === "/v1/wallpapers" && method === "GET") return listWallpapers(request, env);
  if (path === "/v1/wallpapers" && method === "POST") return publishWallpaper(request, env);
  if (item && method === "GET") return getWallpaper(item[1], request, env);
  if (dl && method === "GET") return downloadWallpaper(dl[1], request, env);
  if (preview && method === "GET") return previewWallpaper(preview[1], request, env);
  return error("Not found", request, env, 404);
} };
