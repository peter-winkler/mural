use anyhow::{Context, Result};
use chrono::Utc;
use directories::BaseDirs;
use sqlx::{sqlite::SqlitePool, Row};
use std::path::PathBuf;

use super::models::{Collection, LibrarySortBy, NewWallpaper, Wallpaper, WallpaperFilter};

pub struct LibraryDatabase {
    pool: SqlitePool,
}

impl LibraryDatabase {
    pub async fn new() -> Result<Self> {
        let db_path = Self::get_db_path()?;

        // Create parent directory if it doesn't exist
        if let Some(parent) = db_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let connection_string = format!("sqlite:{}?mode=rwc", db_path.display());

        let pool = SqlitePool::connect(&connection_string)
            .await
            .context("Failed to connect to database")?;

        let db = Self { pool };

        // Run migrations
        db.run_migrations().await?;

        Ok(db)
    }

    fn get_db_path() -> Result<PathBuf> {
        let base_dirs = BaseDirs::new().context("Failed to get base directories")?;
        let data_dir = base_dirs.data_dir();
        let app_dir = data_dir.join("mural");

        Ok(app_dir.join("library.db"))
    }

    async fn run_migrations(&self) -> Result<()> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS wallpapers (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workshop_id TEXT UNIQUE NOT NULL,
                title TEXT NOT NULL,
                description TEXT NOT NULL,
                author TEXT NOT NULL,
                file_path TEXT NOT NULL,
                preview_path TEXT,
                downloaded_at TEXT NOT NULL,
                last_used TEXT,
                favorite BOOLEAN NOT NULL DEFAULT 0,
                tags TEXT NOT NULL DEFAULT '[]'
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS collections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS collection_items (
                collection_id INTEGER NOT NULL,
                wallpaper_id INTEGER NOT NULL,
                PRIMARY KEY (collection_id, wallpaper_id),
                FOREIGN KEY (collection_id) REFERENCES collections(id) ON DELETE CASCADE,
                FOREIGN KEY (wallpaper_id) REFERENCES wallpapers(id) ON DELETE CASCADE
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Create indexes
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_wallpapers_workshop_id ON wallpapers(workshop_id)",
        )
        .execute(&self.pool)
        .await?;

        sqlx::query("CREATE INDEX IF NOT EXISTS idx_wallpapers_favorite ON wallpapers(favorite)")
            .execute(&self.pool)
            .await?;

        // Add source column for distinguishing steam_workshop / mural_created / mural_store.
        // Silently ignored if the column already exists (idempotent on re-run).
        let _ = sqlx::query(
            "ALTER TABLE wallpapers ADD COLUMN source TEXT NOT NULL DEFAULT 'steam_workshop'",
        )
        .execute(&self.pool)
        .await;

        let _ = sqlx::query("ALTER TABLE wallpapers ADD COLUMN mural_version TEXT")
            .execute(&self.pool)
            .await;

        // Which engine plays a Workshop wallpaper that has a native version:
        // NULL is automatic, else "native" or "wallpaper_engine".
        let _ = sqlx::query("ALTER TABLE wallpapers ADD COLUMN preferred_engine TEXT")
            .execute(&self.pool)
            .await;

        // Wallpapers made in Studio have no library row; their favourite flag
        // and collection membership are kept by project path instead.
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS path_favorites (path TEXT PRIMARY KEY NOT NULL)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS collection_paths (
                collection_id INTEGER NOT NULL,
                path TEXT NOT NULL,
                PRIMARY KEY (collection_id, path),
                FOREIGN KEY (collection_id) REFERENCES collections(id) ON DELETE CASCADE
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    // Wallpaper operations

    pub async fn add_wallpaper(&self, wallpaper: NewWallpaper) -> Result<i64> {
        let tags_json = serde_json::to_string(&wallpaper.tags)?;
        let now = Utc::now().to_rfc3339();

        let result = sqlx::query(
            r#"
            INSERT INTO wallpapers (workshop_id, title, description, author, file_path, preview_path, downloaded_at, tags, source, mural_version)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&wallpaper.workshop_id)
        .bind(&wallpaper.title)
        .bind(&wallpaper.description)
        .bind(&wallpaper.author)
        .bind(&wallpaper.file_path)
        .bind(&wallpaper.preview_path)
        .bind(&now)
        .bind(&tags_json)
        .bind(&wallpaper.source)
        .bind(&wallpaper.mural_version)
        .execute(&self.pool)
        .await?;

        Ok(result.last_insert_rowid())
    }

    pub async fn get_wallpaper(&self, id: i64) -> Result<Option<Wallpaper>> {
        let wallpaper = sqlx::query_as::<_, Wallpaper>("SELECT * FROM wallpapers WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;

        Ok(wallpaper)
    }

    pub async fn get_wallpaper_by_workshop_id(
        &self,
        workshop_id: &str,
    ) -> Result<Option<Wallpaper>> {
        let wallpaper =
            sqlx::query_as::<_, Wallpaper>("SELECT * FROM wallpapers WHERE workshop_id = ?")
                .bind(workshop_id)
                .fetch_optional(&self.pool)
                .await?;

        Ok(wallpaper)
    }

    pub async fn list_wallpapers(&self, filter: WallpaperFilter) -> Result<Vec<Wallpaper>> {
        // Build query with proper parameterized placeholders to prevent SQL injection
        let mut conditions = vec!["1=1".to_string()];
        let mut bind_values: Vec<String> = Vec::new();

        if filter.favorite_only {
            conditions.push("favorite = 1".to_string());
        }

        if let Some(ref q) = filter.query {
            conditions.push("(title LIKE ? OR description LIKE ? OR author LIKE ?)".to_string());
            let search_pattern = format!("%{}%", q);
            bind_values.push(search_pattern.clone());
            bind_values.push(search_pattern.clone());
            bind_values.push(search_pattern);
        }

        if filter.collection_id.is_some() {
            conditions.push(
                "id IN (SELECT wallpaper_id FROM collection_items WHERE collection_id = ?)"
                    .to_string(),
            );
        }

        if let Some(ref source) = filter.source {
            conditions.push("source = ?".to_string());
            bind_values.push(source.clone());
        }

        // Determine sort order
        let order_by = match filter.sort_by {
            LibrarySortBy::RecentlyAdded => "downloaded_at DESC",
            LibrarySortBy::RecentlyUsed => "COALESCE(last_used, downloaded_at) DESC",
            LibrarySortBy::Title => "title COLLATE NOCASE ASC",
            LibrarySortBy::Author => "author COLLATE NOCASE ASC",
        };

        let query = format!(
            "SELECT * FROM wallpapers WHERE {} ORDER BY {}",
            conditions.join(" AND "),
            order_by
        );

        // Build and execute query with bound parameters
        let mut query_builder = sqlx::query_as::<_, Wallpaper>(&query);

        // Bind search parameters
        for value in &bind_values {
            query_builder = query_builder.bind(value);
        }

        // Bind collection_id if present
        if let Some(collection_id) = filter.collection_id {
            query_builder = query_builder.bind(collection_id);
        }

        let wallpapers = query_builder.fetch_all(&self.pool).await?;

        Ok(wallpapers)
    }

    /// Remember which engine plays this wallpaper: `None` (automatic: native
    /// unless its conversion dropped something), "native" or "wallpaper_engine".
    pub async fn set_preferred_engine(&self, id: i64, engine: Option<&str>) -> Result<()> {
        if let Some(e) = engine {
            anyhow::ensure!(
                e == "native" || e == "wallpaper_engine",
                "unknown engine '{e}'"
            );
        }
        // NULL is automatic: native unless the conversion was rated major.
        sqlx::query("UPDATE wallpapers SET preferred_engine = ? WHERE id = ?")
            .bind(engine)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn toggle_favorite(&self, id: i64) -> Result<bool> {
        let current = sqlx::query("SELECT favorite FROM wallpapers WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await?
            .get::<bool, _>("favorite");

        let new_value = !current;

        sqlx::query("UPDATE wallpapers SET favorite = ? WHERE id = ?")
            .bind(new_value)
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(new_value)
    }

    pub async fn delete_wallpaper(&self, id: i64) -> Result<()> {
        sqlx::query("DELETE FROM wallpapers WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    /// Delete a wallpaper by its workshop ID
    pub async fn delete_wallpaper_by_workshop_id(&self, workshop_id: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM wallpapers WHERE workshop_id = ?")
            .bind(workshop_id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    pub async fn update_author(&self, workshop_id: &str, author: &str) -> Result<()> {
        sqlx::query("UPDATE wallpapers SET author = ? WHERE workshop_id = ?")
            .bind(author)
            .bind(workshop_id)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    pub async fn get_all_workshop_ids(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT workshop_id FROM wallpapers")
            .fetch_all(&self.pool)
            .await?;

        let ids = rows
            .into_iter()
            .map(|row| row.get::<String, _>("workshop_id"))
            .collect();

        Ok(ids)
    }

    pub async fn update_preview_path(&self, workshop_id: &str, path: &str) -> Result<()> {
        sqlx::query("UPDATE wallpapers SET preview_path = ? WHERE workshop_id = ?")
            .bind(path)
            .bind(workshop_id)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    /// Returns workshop_ids for all entries whose preview_path is an http(s) URL.
    pub async fn get_cdn_preview_ids(&self) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT workshop_id FROM wallpapers WHERE preview_path LIKE 'https://%' OR preview_path LIKE 'http://%'"
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| row.get::<String, _>("workshop_id"))
            .collect())
    }

    // Collection operations

    pub async fn create_collection(&self, name: &str) -> Result<i64> {
        let now = Utc::now().to_rfc3339();

        let result = sqlx::query("INSERT INTO collections (name, created_at) VALUES (?, ?)")
            .bind(name)
            .bind(&now)
            .execute(&self.pool)
            .await?;

        Ok(result.last_insert_rowid())
    }

    pub async fn list_collections(&self) -> Result<Vec<Collection>> {
        let collections =
            sqlx::query_as::<_, Collection>("SELECT * FROM collections ORDER BY created_at DESC")
                .fetch_all(&self.pool)
                .await?;

        Ok(collections)
    }

    pub async fn delete_collection(&self, id: i64) -> Result<()> {
        sqlx::query("DELETE FROM collections WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM collection_paths WHERE collection_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    pub async fn add_to_collection(&self, collection_id: i64, wallpaper_id: i64) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO collection_items (collection_id, wallpaper_id) VALUES (?, ?)",
        )
        .bind(collection_id)
        .bind(wallpaper_id)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    // Wallpapers made in Studio, keyed by project path

    /// Flip a project's favourite flag; returns the new state.
    pub async fn toggle_path_favorite(&self, path: &str) -> Result<bool> {
        let removed = sqlx::query("DELETE FROM path_favorites WHERE path = ?")
            .bind(path)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed > 0 {
            return Ok(false);
        }
        sqlx::query("INSERT INTO path_favorites (path) VALUES (?)")
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(true)
    }

    pub async fn add_path_to_collection(&self, collection_id: i64, path: &str) -> Result<()> {
        sqlx::query("INSERT OR IGNORE INTO collection_paths (collection_id, path) VALUES (?, ?)")
            .bind(collection_id)
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Drop a project's marks (when the project is deleted).
    pub async fn forget_path(&self, path: &str) -> Result<()> {
        sqlx::query("DELETE FROM path_favorites WHERE path = ?")
            .bind(path)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM collection_paths WHERE path = ?")
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn path_marks(&self) -> Result<PathMarks> {
        let favorites = sqlx::query("SELECT path FROM path_favorites ORDER BY path")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| r.get::<String, _>("path"))
            .collect();
        let collections = sqlx::query(
            "SELECT collection_id, path FROM collection_paths ORDER BY collection_id, path",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| (r.get::<i64, _>("collection_id"), r.get::<String, _>("path")))
        .collect();
        Ok(PathMarks {
            favorites,
            collections,
        })
    }

    // Statistics

    pub async fn get_stats(&self) -> Result<LibraryStats> {
        let total_wallpapers = sqlx::query("SELECT COUNT(*) as count FROM wallpapers")
            .fetch_one(&self.pool)
            .await?
            .get::<i64, _>("count");

        let total_favorites =
            sqlx::query(
                "SELECT (SELECT COUNT(*) FROM wallpapers WHERE favorite = 1) \
                 + (SELECT COUNT(*) FROM path_favorites) as count",
            )
            .fetch_one(&self.pool)
            .await?
            .get::<i64, _>("count");

        let total_collections = sqlx::query("SELECT COUNT(*) as count FROM collections")
            .fetch_one(&self.pool)
            .await?
            .get::<i64, _>("count");

        Ok(LibraryStats {
            total_wallpapers,
            total_favorites,
            total_collections,
        })
    }
}

/// Favourites and collection membership of wallpapers made in Studio.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PathMarks {
    pub favorites: Vec<String>,
    /// (collection id, project path)
    pub collections: Vec<(i64, String)>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LibraryStats {
    pub total_wallpapers: i64,
    pub total_favorites: i64,
    pub total_collections: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn in_memory_db() -> LibraryDatabase {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("Failed to open in-memory SQLite");
        let db = LibraryDatabase { pool };
        db.run_migrations().await.expect("migrations failed");
        db
    }

    #[tokio::test]
    async fn test_database_creation() {
        let db = in_memory_db().await;
        let stats = db.get_stats().await;
        assert!(stats.is_ok());
    }

    #[tokio::test]
    async fn test_add_wallpaper() {
        let db = in_memory_db().await;

        let wallpaper = NewWallpaper {
            workshop_id: "test_workshop_001".to_string(),
            title: "Test Wallpaper".to_string(),
            description: "A test wallpaper".to_string(),
            author: "Test Author".to_string(),
            file_path: "/path/to/wallpaper".to_string(),
            preview_path: Some("/path/to/preview.jpg".to_string()),
            tags: vec!["test".to_string(), "anime".to_string()],
            source: "steam_workshop".to_string(),
            mural_version: None,
        };

        let id = db.add_wallpaper(wallpaper).await;
        assert!(id.is_ok());
    }

    #[tokio::test]
    async fn projects_are_favourited_and_collected_by_path() {
        let db = in_memory_db().await;
        let p = "/data/created/nebula";
        assert!(db.toggle_path_favorite(p).await.unwrap());
        assert_eq!(db.get_stats().await.unwrap().total_favorites, 1);
        let c = db.create_collection("Space").await.unwrap();
        db.add_path_to_collection(c, p).await.unwrap();
        db.add_path_to_collection(c, p).await.unwrap();
        let marks = db.path_marks().await.unwrap();
        assert_eq!(marks.favorites, vec![p.to_string()]);
        assert_eq!(marks.collections, vec![(c, p.to_string())]);

        assert!(!db.toggle_path_favorite(p).await.unwrap());
        assert_eq!(db.get_stats().await.unwrap().total_favorites, 0);
        db.delete_collection(c).await.unwrap();
        assert!(db.path_marks().await.unwrap().collections.is_empty());

        db.toggle_path_favorite(p).await.unwrap();
        let c2 = db.create_collection("Again").await.unwrap();
        db.add_path_to_collection(c2, p).await.unwrap();
        db.forget_path(p).await.unwrap();
        let marks = db.path_marks().await.unwrap();
        assert!(marks.favorites.is_empty() && marks.collections.is_empty());
    }

    #[tokio::test]
    async fn preferred_engine_is_remembered_and_automatic_is_the_default() {
        let db = in_memory_db().await;
        let id = db
            .add_wallpaper(NewWallpaper {
                workshop_id: "2326102392".into(),
                title: "Cybering".into(),
                description: String::new(),
                author: "Bewie".into(),
                file_path: "/w".into(),
                preview_path: None,
                tags: vec![],
                source: "steam_workshop".into(),
                mural_version: None,
            })
            .await
            .unwrap();
        async fn engine(db: &LibraryDatabase) -> Option<String> {
            db.list_wallpapers(WallpaperFilter::default()).await.unwrap()[0]
                .preferred_engine
                .clone()
        }
        assert_eq!(engine(&db).await, None);
        db.set_preferred_engine(id, Some("wallpaper_engine")).await.unwrap();
        assert_eq!(engine(&db).await.as_deref(), Some("wallpaper_engine"));
        db.set_preferred_engine(id, Some("native")).await.unwrap();
        assert_eq!(engine(&db).await.as_deref(), Some("native"));
        db.set_preferred_engine(id, None).await.unwrap();
        assert_eq!(engine(&db).await, None);
        assert!(db.set_preferred_engine(id, Some("mpv")).await.is_err());
    }
}
