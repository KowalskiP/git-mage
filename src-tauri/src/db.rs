use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{AppError, AppResult};
use crate::model::{Profile, RepoMeta};
use crate::supervisor::AgentSession;

/// SQLite-backed repository registry. Wrapped in a Mutex so it can live in
/// Tauri managed state (SPEC §5.5: app data in SQLite, WAL mode).
pub struct Db(pub Mutex<Connection>);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS repos (
  id          INTEGER PRIMARY KEY,
  path        TEXT    NOT NULL UNIQUE,
  name        TEXT    NOT NULL,
  alias       TEXT,
  favorite    INTEGER NOT NULL DEFAULT 0,
  last_opened INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS agent_sessions (
  id            TEXT PRIMARY KEY,
  agent_id      TEXT NOT NULL,
  agent_name    TEXT NOT NULL,
  branch        TEXT NOT NULL,
  worktree_path TEXT NOT NULL,
  created_at    INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS profiles (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  name           TEXT NOT NULL,
  user_name      TEXT NOT NULL DEFAULT '',
  user_email     TEXT NOT NULL DEFAULT '',
  signing_key    TEXT NOT NULL DEFAULT '',
  signing_format TEXT NOT NULL DEFAULT '',
  ssh_key_path   TEXT NOT NULL DEFAULT ''
);
";

fn row_to_meta(r: &rusqlite::Row) -> rusqlite::Result<RepoMeta> {
    Ok(RepoMeta {
        id: r.get(0)?,
        path: r.get(1)?,
        name: r.get(2)?,
        alias: r.get(3)?,
        favorite: r.get::<_, i64>(4)? != 0,
        last_opened: r.get(5)?,
    })
}

const COLS: &str = "id, path, name, alias, favorite, last_opened";

fn registered_paths(conn: &Connection) -> AppResult<HashMap<PathBuf, String>> {
    let mut statement = conn.prepare("SELECT path FROM repos ORDER BY id")?;
    let paths = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut aliases = HashMap::new();
    for path in paths {
        let path = path?;
        if let Ok(canonical) = std::fs::canonicalize(&path) {
            aliases.entry(canonical).or_insert(path);
        }
    }
    Ok(aliases)
}

impl Db {
    pub fn open(path: &Path) -> AppResult<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Synchronize committed settings and profile updates before returning.
        conn.pragma_update(None, "synchronous", "FULL")?;
        #[cfg(target_os = "macos")]
        {
            // Flush through the device's write cache for commits and checkpoints.
            conn.pragma_update(None, "fullfsync", true)?;
            conn.pragma_update(None, "checkpoint_fullfsync", true)?;
        }
        conn.execute_batch(SCHEMA)?;
        Ok(Db(Mutex::new(conn)))
    }

    pub fn list(&self) -> AppResult<Vec<RepoMeta>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM repos ORDER BY favorite DESC, last_opened DESC"
        ))?;
        let rows = stmt.query_map([], row_to_meta)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_or_touch(&self, path: &str, name: &str) -> AppResult<RepoMeta> {
        let conn = self.0.lock().unwrap();
        let exact_exists = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM repos WHERE path = ?1)",
            [path],
            |row| row.get::<_, bool>(0),
        )?;
        let aliases = if exact_exists { None } else { Some(registered_paths(&conn)?) };
        let preferred = aliases.as_ref().and_then(|aliases| {
            std::fs::canonicalize(path).ok().and_then(|canonical| aliases.get(&canonical))
        }).map_or(path, String::as_str);
        conn.execute(
            "INSERT INTO repos (path, name, last_opened)
             VALUES (?1, ?2, strftime('%s','now'))
             ON CONFLICT(path) DO UPDATE SET last_opened = strftime('%s','now')",
            params![preferred, name],
        )?;
        let meta = conn.query_row(
            &format!("SELECT {COLS} FROM repos WHERE path = ?1"),
            params![preferred],
            row_to_meta,
        )?;
        Ok(meta)
    }

    pub fn registered_paths(&self) -> AppResult<HashMap<PathBuf, String>> {
        registered_paths(&self.0.lock().unwrap())
    }

    pub fn remove(&self, id: i64) -> AppResult<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM repos WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_favorite(&self, id: i64, fav: bool) -> AppResult<()> {
        self.0.lock().unwrap().execute(
            "UPDATE repos SET favorite = ?2 WHERE id = ?1",
            params![id, fav as i64],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        let conn = self.0.lock().unwrap();
        Ok(conn
            .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?)
    }

    /// Optional startup preferences must not prevent opening the database.
    pub fn startup_setting(&self, key: &str) -> AppResult<Option<String>> {
        match self.get_setting(key) {
            Err(AppError::Db(
                rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::FromSqlConversionFailure(..) | rusqlite::Error::Utf8Error(..),
            )) => {
                eprintln!("Ignoring unreadable startup preference '{key}'");
                Ok(None)
            }
            result => result,
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) -> AppResult<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn profiles(&self) -> AppResult<Vec<Profile>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, user_name, user_email, signing_key, signing_format, ssh_key_path
             FROM profiles ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Profile {
                id: r.get(0)?,
                name: r.get(1)?,
                user_name: r.get(2)?,
                user_email: r.get(3)?,
                signing_key: r.get(4)?,
                signing_format: r.get(5)?,
                ssh_key_path: r.get(6)?,
            })
        })?;
        let mut profiles = Vec::new();
        for row in rows {
            match row {
                Ok(profile) if !profile.name.trim().is_empty() => profiles.push(profile),
                Ok(_) | Err(rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::FromSqlConversionFailure(..) | rusqlite::Error::Utf8Error(..)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(profiles)
    }

    /// Insert (id == 0) or update a profile; returns it with its row id.
    pub fn save_profile(&self, p: &Profile) -> AppResult<Profile> {
        if p.name.trim().is_empty() {
            return Err(AppError::Msg("Enter a profile name".into()));
        }
        let conn = self.0.lock().unwrap();
        let id = if p.id == 0 {
            conn.execute(
                "INSERT INTO profiles
                   (name, user_name, user_email, signing_key, signing_format, ssh_key_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![p.name, p.user_name, p.user_email, p.signing_key, p.signing_format, p.ssh_key_path],
            )?;
            conn.last_insert_rowid()
        } else {
            conn.execute(
                "UPDATE profiles SET name=?2, user_name=?3, user_email=?4,
                   signing_key=?5, signing_format=?6, ssh_key_path=?7 WHERE id=?1",
                params![p.id, p.name, p.user_name, p.user_email, p.signing_key, p.signing_format, p.ssh_key_path],
            )?;
            p.id
        };
        Ok(Profile { id, ..p.clone() })
    }

    pub fn delete_profile(&self, id: i64) -> AppResult<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM profiles WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Persist an agent session so it survives app restarts (SPEC §M7). The pty
    /// process itself does not survive — restored sessions show as "exited".
    pub fn save_session(&self, s: &AgentSession, created_at: i64) -> AppResult<()> {
        self.0.lock().unwrap().execute(
            "INSERT OR REPLACE INTO agent_sessions
               (id, agent_id, agent_name, branch, worktree_path, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![s.id, s.agent_id, s.agent_name, s.branch, s.worktree_path, created_at],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> AppResult<()> {
        self.0.lock().unwrap().execute(
            "DELETE FROM agent_sessions WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    /// Persisted sessions (newest first), each marked "exited" — callers merge
    /// these with the live in-memory sessions.
    pub fn list_sessions(&self) -> AppResult<Vec<AgentSession>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, agent_id, agent_name, branch, worktree_path
             FROM agent_sessions ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AgentSession {
                id: r.get(0)?,
                agent_id: r.get(1)?,
                agent_name: r.get(2)?,
                branch: r.get(3)?,
                worktree_path: r.get(4)?,
                status: "exited".into(),
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> AgentSession {
        AgentSession {
            id: id.into(),
            agent_id: "claude".into(),
            agent_name: "Claude Code".into(),
            branch: "agent/x".into(),
            worktree_path: "/tmp/wt".into(),
            status: "running".into(),
        }
    }

    #[test]
    #[cfg(unix)]
    fn opening_the_same_checkout_through_a_symlink_keeps_its_registration() {
        let fixture = tempfile::tempdir().unwrap();
        let checkout = fixture.path().join("checkout");
        let alias = fixture.path().join("shortcut");
        std::fs::create_dir(&checkout).unwrap();
        std::os::unix::fs::symlink(&checkout, &alias).unwrap();
        let db = Db::open(&fixture.path().join("repos.sqlite")).unwrap();
        let saved = db.add_or_touch(alias.to_str().unwrap(), "shortcut").unwrap();
        db.set_favorite(saved.id, true).unwrap();
        db.0.lock().unwrap().execute(
            "UPDATE repos SET alias = 'Review checkout' WHERE id = ?1", [saved.id],
        ).unwrap();

        let reopened = db.add_or_touch(checkout.to_str().unwrap(), "checkout").unwrap();
        assert_eq!(reopened.id, saved.id);
        assert_eq!(reopened.path, saved.path);
        assert_eq!(reopened.alias.as_deref(), Some("Review checkout"));
        assert!(reopened.favorite);
        assert_eq!(db.list().unwrap().len(), 1);
        assert_eq!(db.registered_paths().unwrap()[&checkout.canonicalize().unwrap()], saved.path);
    }

    #[test]
    fn agent_session_round_trip_and_ordering() {
        let dir = std::env::temp_dir().join(format!("gitmage-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.sqlite")).unwrap();

        db.save_session(&session("s1"), 100).unwrap();
        db.save_session(&session("s2"), 200).unwrap();

        let list = db.list_sessions().unwrap();
        assert_eq!(list.len(), 2);
        // Newest (higher created_at) first; restored as "exited".
        assert_eq!(list[0].id, "s2");
        assert_eq!(list[1].id, "s1");
        assert_eq!(list[0].status, "exited");
        assert_eq!(list[0].agent_name, "Claude Code");

        db.delete_session("s1").unwrap();
        let list = db.list_sessions().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "s2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_valid_profiles_available_when_legacy_rows_have_no_name() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("profiles.sqlite");
        let legacy = Connection::open(&file).unwrap();
        legacy.execute_batch("
            CREATE TABLE profiles (
                id INTEGER PRIMARY KEY,
                name TEXT,
                user_name TEXT NOT NULL DEFAULT '',
                user_email TEXT NOT NULL DEFAULT '',
                signing_key TEXT NOT NULL DEFAULT '',
                signing_format TEXT NOT NULL DEFAULT '',
                ssh_key_path TEXT NOT NULL DEFAULT ''
            );
            INSERT INTO profiles (name) VALUES (NULL), ('   '), (CAST(x'FF' AS TEXT)), ('Work');
        ").unwrap();
        drop(legacy);

        let db = Db::open(&file).unwrap();
        let profiles = db.profiles().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Work");
        assert!(db.save_profile(&Profile::default()).is_err());
        let count: i64 = db.0.lock().unwrap()
            .query_row("SELECT count(*) FROM profiles", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 4);
    }

    #[test]
    fn missing_settings_and_invalid_settings_are_distinct() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("settings.sqlite");
        let db = Db::open(&file).unwrap();
        assert_eq!(db.get_setting("sample").unwrap(), None);
        db.0.lock().unwrap().execute("INSERT INTO settings (key, value) VALUES ('sample', x'FF')", []).unwrap();
        assert!(db.get_setting("sample").is_err());
        assert_eq!(db.startup_setting("sample").unwrap(), None);
        db.0.lock().unwrap().execute("INSERT INTO settings (key, value) VALUES ('invalid-text', CAST(x'FF' AS TEXT))", []).unwrap();
        assert_eq!(db.startup_setting("invalid-text").unwrap(), None);
        db.set_setting("sample", "saved").unwrap();
        assert_eq!(db.startup_setting("sample").unwrap().as_deref(), Some("saved"));
        drop(db);
        assert_eq!(Db::open(&file).unwrap().get_setting("sample").unwrap().as_deref(), Some("saved"));
    }

    #[test]
    fn settings_survive_process_exit_during_a_write() {
        const FIXTURE: &str = "GITMAGE_SETTINGS_EXIT_FIXTURE";
        if let Some(path) = std::env::var_os(FIXTURE) {
            let db = Db::open(Path::new(&path)).unwrap();
            db.set_setting("appearance", "updated").unwrap();
            let conn = db.0.lock().unwrap();
            conn.execute_batch("
                BEGIN IMMEDIATE;
                UPDATE settings SET value = 'interrupted' WHERE key = 'appearance';
                DELETE FROM settings WHERE key = 'locale';
            ").unwrap();
            // Skip Rust destructors and SQLite's normal shutdown.
            std::process::exit(0);
        }

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.sqlite");
        {
            let db = Db::open(&path).unwrap();
            db.set_setting("appearance", "original").unwrap();
            db.set_setting("locale", "ru").unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "db::tests::settings_survive_process_exit_during_a_write"])
            .env(FIXTURE, &path)
            .status().unwrap();
        assert!(status.success());
        assert!(path.with_extension("sqlite-wal").exists(), "child must leave its WAL behind");

        let recovered = Db::open(&path).unwrap();
        assert_eq!(recovered.get_setting("appearance").unwrap().as_deref(), Some("updated"));
        assert_eq!(recovered.get_setting("locale").unwrap().as_deref(), Some("ru"));
    }

    #[test]
    fn profile_crud_round_trip() {
        let dir = std::env::temp_dir().join(format!("gitmage-prof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.sqlite")).unwrap();

        let mut p = Profile {
            name: "Work".into(),
            user_name: "Ann".into(),
            user_email: "ann@work.com".into(),
            ..Default::default()
        };
        let saved = db.save_profile(&p).unwrap();
        assert!(saved.id > 0);

        // Update via the returned id.
        p.id = saved.id;
        p.user_email = "ann@corp.com".into();
        db.save_profile(&p).unwrap();

        let all = db.profiles().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].user_email, "ann@corp.com");

        db.delete_profile(saved.id).unwrap();
        assert_eq!(db.profiles().unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
