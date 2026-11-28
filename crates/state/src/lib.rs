use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

mod networks;
mod volumes;
pub use networks::{AttachNetwork, EndpointRecord, NetworkRecord, RemoveNetwork};
pub use volumes::VolumeRecord;

pub struct Store {
    connection: Mutex<Connection>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageRecord {
    pub reference: String,
    pub id: String,
    pub manifest_digest: String,
    pub config_json: String,
    pub manifest_json: String,
    pub size: i64,
}

#[derive(Debug)]
pub struct ContainerRecord {
    pub id: String,
    pub name: String,
    pub image: String,
    pub config: String,
    pub status: String,
    pub exit_code: Option<i64>,
    pub runtime_error: Option<String>,
    pub started: bool,
    pub created: i64,
    pub last_exit: i64,
    pub manually_stopped: bool,
    pub restart_count: i64,
}

pub struct ExecRecord {
    pub id: String,
    pub container_id: String,
    pub config: String,
    pub status: String,
    pub exit_code: Option<i64>,
}

const CONTAINERS: &str = "SELECT c.id, c.name, c.image, c.config, c.status,
    r.exit_code, r.error, r.started, r.created,
    coalesce((SELECT max(sequence) FROM container_exits WHERE container_id = c.id), 0),
    r.manually_stopped, r.restart_count
    FROM containers c JOIN container_runs r ON r.id = c.id";

impl Store {
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS engine_metadata (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             ) STRICT;
             INSERT INTO engine_metadata (key, value) VALUES ('engine_id', lower(hex(randomblob(16))))
             ON CONFLICT(key) DO NOTHING;
             CREATE TABLE IF NOT EXISTS containers (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 image TEXT NOT NULL,
                 config TEXT NOT NULL,
                 status TEXT NOT NULL DEFAULT 'reserved'
             ) STRICT;
             CREATE TABLE IF NOT EXISTS container_runs (
                 id TEXT PRIMARY KEY REFERENCES containers(id) ON DELETE CASCADE,
                 created INTEGER NOT NULL DEFAULT (unixepoch()),
                 started INTEGER NOT NULL DEFAULT 0,
                 exit_code INTEGER,
                 error TEXT,
                 manually_stopped INTEGER NOT NULL DEFAULT 0,
                 restart_count INTEGER NOT NULL DEFAULT 0
             ) STRICT;
             CREATE TABLE IF NOT EXISTS container_exits (
                 container_id TEXT NOT NULL REFERENCES containers(id) ON DELETE CASCADE,
                 sequence INTEGER NOT NULL,
                 exit_code INTEGER NOT NULL,
                 error TEXT,
                 PRIMARY KEY (container_id, sequence)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS execs (
                 id TEXT PRIMARY KEY,
                 container_id TEXT NOT NULL REFERENCES containers(id) ON DELETE CASCADE,
                 config TEXT NOT NULL,
                 status TEXT NOT NULL DEFAULT 'created',
                 exit_code INTEGER
             ) STRICT;
             CREATE TABLE IF NOT EXISTS volumes (
                 name TEXT PRIMARY KEY,
                 labels_json TEXT NOT NULL,
                 created INTEGER NOT NULL DEFAULT (unixepoch())
             ) STRICT;
             CREATE TABLE IF NOT EXISTS networks (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 labels_json TEXT NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS network_endpoints (
                 container_id TEXT PRIMARY KEY REFERENCES containers(id) ON DELETE CASCADE,
                 network_id TEXT NOT NULL REFERENCES networks(id) ON DELETE CASCADE,
                 address INTEGER NOT NULL CHECK(address BETWEEN 2 AND 254),
                 aliases_json TEXT NOT NULL
             ) STRICT;
             CREATE INDEX IF NOT EXISTS network_endpoints_network ON network_endpoints(network_id);
             CREATE TABLE IF NOT EXISTS image_refs (
                 reference TEXT PRIMARY KEY,
                 id TEXT NOT NULL,
                 manifest_digest TEXT NOT NULL,
                 config_json TEXT NOT NULL,
                 manifest_json TEXT NOT NULL,
                 size INTEGER NOT NULL CHECK(size >= 0)
             ) STRICT;",
        )?;
        for statement in [
            "ALTER TABLE container_runs ADD COLUMN manually_stopped INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE container_runs ADD COLUMN restart_count INTEGER NOT NULL DEFAULT 0",
        ] {
            match connection.execute(statement, []) {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(_, Some(ref message)))
                    if message.contains("duplicate column name") => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn reserve_container(
        &self,
        id: &str,
        name: &str,
        image: &str,
        config: &str,
    ) -> rusqlite::Result<bool> {
        let affected = self.connection()?.execute(
            "INSERT INTO containers (id, name, image, config) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO NOTHING",
            params![id, name, image, config],
        )?;
        Ok(affected == 1)
    }

    pub fn release_reservation(&self, id: &str) -> rusqlite::Result<bool> {
        let affected = self.connection()?.execute(
            "DELETE FROM containers WHERE id = ?1 AND status = 'reserved'",
            [id],
        )?;
        Ok(affected == 1)
    }

    pub fn publish_container(&self, id: &str) -> rusqlite::Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE containers SET status = 'created' WHERE id = ? AND status = 'reserved'",
            [id],
        )? != 1
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        tx.execute("INSERT INTO container_runs (id) VALUES (?)", [id])?;
        tx.commit()
    }

    pub fn container(
        &self,
        name: &str,
        include_removed: bool,
    ) -> rusqlite::Result<Option<ContainerRecord>> {
        let connection = self.connection()?;
        let name = name.strip_prefix('/').unwrap_or(name);
        let exact = connection
            .query_row(
                &format!("{CONTAINERS} WHERE c.id = ?1 AND (?2 OR c.status != 'removed')"),
                params![name, include_removed],
                container_record,
            )
            .optional()?;
        if exact.is_some() {
            return Ok(exact);
        }
        let exact_name = connection
            .query_row(
                &format!("{CONTAINERS} WHERE c.status != 'removed' AND c.name = ?"),
                [name],
                container_record,
            )
            .optional()?;
        if exact_name.is_some()
            || name.len() < 12
            || !name.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Ok(exact_name);
        }
        let mut query = connection.prepare_cached(&format!(
            "{CONTAINERS} WHERE c.status != 'removed' AND substr(c.id, 1, length(?1)) = ?1 LIMIT 2"
        ))?;
        let mut records = query.query_map([name], container_record)?;
        let first = records.next().transpose()?;
        if records.next().transpose()?.is_some() {
            return Ok(None);
        }
        Ok(first)
    }

    pub fn containers(&self) -> rusqlite::Result<Vec<ContainerRecord>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare_cached(&format!(
            "{CONTAINERS} WHERE c.status != 'removed' ORDER BY r.created DESC, c.id"
        ))?;
        statement.query_map([], container_record)?.collect()
    }

    /// Changes a visible container's name unless the name is already reserved.
    /// The unique index also protects reservations made by separate connections.
    pub fn rename_container(&self, id: &str, name: &str) -> rusqlite::Result<bool> {
        let changed = self.connection()?.execute(
            "UPDATE containers SET name = ?2
             WHERE id = ?1 AND status IN ('created', 'starting', 'running', 'restarting', 'exited')
               AND NOT EXISTS (SELECT 1 FROM containers WHERE name = ?2 AND id != ?1)",
            params![id, name],
        )?;
        Ok(changed == 1)
    }

    pub fn claim_start(&self, id: &str) -> rusqlite::Result<bool> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE containers SET status = 'starting' WHERE id = ? AND status IN ('created', 'exited')",
            [id],
        )? == 0
        {
            return Ok(false);
        }
        tx.execute(
            "UPDATE container_runs SET started = 0, exit_code = NULL, error = NULL, manually_stopped = 0, restart_count = 0 WHERE id = ?",
            [id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn mark_manually_stopped(&self, id: &str) -> rusqlite::Result<()> {
        self.connection()?.execute(
            "UPDATE container_runs SET manually_stopped = 1 WHERE id = ?",
            [id],
        )?;
        Ok(())
    }

    pub fn mark_restarting(
        &self,
        id: &str,
        status: i64,
        error: Option<&str>,
    ) -> rusqlite::Result<i64> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        tx.execute(
            "UPDATE containers SET status = 'restarting' WHERE id = ?1 AND status IN ('starting', 'running')",
            [id],
        )?;
        tx.execute(
            "UPDATE container_runs SET started = 1, exit_code = ?2, error = ?3, restart_count = restart_count + 1 WHERE id = ?1",
            params![id, status, error],
        )?;
        tx.execute(
            "INSERT INTO container_exits (container_id, sequence, exit_code, error)
             SELECT ?1, coalesce(max(sequence), 0) + 1, ?2, ?3 FROM container_exits WHERE container_id = ?1",
            params![id, status, error],
        )?;
        let count: i64 = tx.query_row(
            "SELECT restart_count FROM container_runs WHERE id = ?",
            [id],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(count)
    }

    pub fn resume_restart(&self, id: &str) -> rusqlite::Result<bool> {
        let affected = self.connection()?.execute(
            "UPDATE containers SET status = 'starting'
             WHERE id = ?1 AND status = 'restarting'
               AND EXISTS (SELECT 1 FROM container_runs r WHERE r.id = ?1 AND r.manually_stopped = 0)",
            [id],
        )?;
        Ok(affected == 1)
    }

    pub fn mark_running(&self, id: &str) -> rusqlite::Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE containers SET status = 'running' WHERE id = ? AND status = 'starting'",
            [id],
        )? == 1
        {
            tx.execute("UPDATE container_runs SET started = 1 WHERE id = ?", [id])?;
        }
        tx.commit()
    }

    pub fn finish_container(
        &self,
        id: &str,
        status: i64,
        started: bool,
        error: Option<&str>,
        removed: bool,
    ) -> rusqlite::Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE containers SET status = CASE WHEN ?2 THEN 'removed' ELSE 'exited' END,
             name = CASE WHEN ?2 THEN '~' || id ELSE name END WHERE id = ?1 AND status IN ('starting', 'running', 'restarting')",
            params![id, removed],
        )? == 1 {
            tx.execute("UPDATE container_runs SET exit_code = ?2, started = ?3, error = ?4 WHERE id = ?1", params![id, status, started, error])?;
            tx.execute(
                "INSERT INTO container_exits (container_id, sequence, exit_code, error)
                 SELECT ?1, coalesce(max(sequence), 0) + 1, ?2, ?3 FROM container_exits WHERE container_id = ?1",
                params![id, status, error],
            )?;
        }
        tx.commit()
    }

    pub fn exit_after(
        &self,
        id: &str,
        sequence: i64,
    ) -> rusqlite::Result<Option<(i64, Option<String>)>> {
        self.connection()?.query_row(
            "SELECT exit_code, error FROM container_exits WHERE container_id = ?1 AND sequence > ?2 ORDER BY sequence LIMIT 1",
            params![id, sequence],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()
    }

    pub fn claim_remove(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self.connection()?.execute("UPDATE containers SET status = 'removing' WHERE id = ? AND status IN ('created', 'exited', 'removing')", [id])? == 1)
    }

    pub fn complete_remove(&self, id: &str) -> rusqlite::Result<()> {
        self.connection()?.execute("UPDATE containers SET status = 'removed', name = '~' || id WHERE id = ? AND status = 'removing'", [id])?;
        Ok(())
    }

    pub fn create_exec(
        &self,
        id: &str,
        container_id: &str,
        config: &str,
    ) -> rusqlite::Result<bool> {
        Ok(self.connection()?.execute(
            "INSERT INTO execs (id, container_id, config) SELECT ?1, id, ?3 FROM containers
             WHERE id = ?2 AND status = 'running'",
            params![id, container_id, config],
        )? == 1)
    }

    pub fn exec(&self, id: &str) -> rusqlite::Result<Option<ExecRecord>> {
        self.connection()?
            .query_row(
                "SELECT id, container_id, config, status, exit_code FROM execs WHERE id = ?",
                [id],
                |row| {
                    Ok(ExecRecord {
                        id: row.get(0)?,
                        container_id: row.get(1)?,
                        config: row.get(2)?,
                        status: row.get(3)?,
                        exit_code: row.get(4)?,
                    })
                },
            )
            .optional()
    }

    pub fn claim_exec(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self.connection()?.execute(
            "UPDATE execs SET status = 'running' WHERE id = ? AND status = 'created'
             AND EXISTS (SELECT 1 FROM containers c WHERE c.id = execs.container_id AND c.status = 'running')", [id],
        )? == 1)
    }

    pub fn finish_exec(&self, id: &str, code: i64) -> rusqlite::Result<()> {
        self.connection()?.execute(
            "UPDATE execs SET status = 'exited', exit_code = ?2 WHERE id = ?1 AND status = 'running'", params![id, code],
        )?;
        Ok(())
    }

    pub fn engine_id(&self) -> rusqlite::Result<String> {
        self.connection()?.query_row(
            "SELECT value FROM engine_metadata WHERE key = 'engine_id'",
            [],
            |row| row.get(0),
        )
    }

    pub fn tag_image(&self, record: &ImageRecord) -> rusqlite::Result<()> {
        self.connection()?.execute(
            "INSERT INTO image_refs (reference, id, manifest_digest, config_json, manifest_json, size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(reference) DO UPDATE SET id = excluded.id, manifest_digest = excluded.manifest_digest,
             config_json = excluded.config_json, manifest_json = excluded.manifest_json, size = excluded.size",
            params![record.reference, record.id, record.manifest_digest, record.config_json, record.manifest_json, record.size],
        )?;
        Ok(())
    }

    pub fn images(&self) -> rusqlite::Result<Vec<ImageRecord>> {
        let connection = self.connection()?;
        let mut sql = connection.prepare_cached(
            "SELECT reference, id, manifest_digest, config_json, manifest_json, size FROM image_refs ORDER BY reference",
        )?;
        sql.query_map([], |row| {
            Ok(ImageRecord {
                reference: row.get(0)?,
                id: row.get(1)?,
                manifest_digest: row.get(2)?,
                config_json: row.get(3)?,
                manifest_json: row.get(4)?,
                size: row.get(5)?,
            })
        })?
        .collect()
    }

    pub fn image_count(&self) -> rusqlite::Result<u64> {
        self.connection()?
            .query_row("SELECT COUNT(DISTINCT id) FROM image_refs", [], |row| {
                row.get(0)
            })
    }

    pub fn untag_images(&self, records: &[&ImageRecord]) -> rusqlite::Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        for record in records {
            let removed = transaction.execute(
                "DELETE FROM image_refs WHERE reference = ?1 AND id = ?2",
                params![record.reference, record.id],
            )?;
            if removed != 1 {
                return Ok(false);
            }
        }
        transaction.commit()?;
        Ok(true)
    }

    fn connection(&self) -> rusqlite::Result<MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)
    }
}

fn container_record(row: &Row<'_>) -> rusqlite::Result<ContainerRecord> {
    Ok(ContainerRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        image: row.get(2)?,
        config: row.get(3)?,
        status: row.get(4)?,
        exit_code: row.get(5)?,
        runtime_error: row.get(6)?,
        started: row.get(7)?,
        created: row.get(8)?,
        last_exit: row.get(9)?,
        manually_stopped: row.get(10)?,
        restart_count: row.get(11)?,
    })
}
