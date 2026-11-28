use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use crate::Store;

pub struct VolumeRecord {
    pub name: String,
    pub labels_json: String,
    pub created: i64,
}

const VOLUMES: &str = "SELECT name, labels_json, created FROM volumes";

impl Store {
    pub fn create_local_volume(
        &self,
        name: &str,
        labels_json: &str,
    ) -> rusqlite::Result<VolumeRecord> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "INSERT INTO volumes (name, labels_json) VALUES (?1, ?2) ON CONFLICT(name) DO NOTHING",
            params![name, labels_json],
        )?;
        let record =
            transaction.query_row(&format!("{VOLUMES} WHERE name = ?"), [name], read_volume)?;
        transaction.commit()?;
        Ok(record)
    }

    pub fn local_volume(&self, name: &str) -> rusqlite::Result<Option<VolumeRecord>> {
        self.connection()?
            .query_row(&format!("{VOLUMES} WHERE name = ?"), [name], read_volume)
            .optional()
    }

    pub fn local_volumes(&self) -> rusqlite::Result<Vec<VolumeRecord>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(&format!("{VOLUMES} ORDER BY name"))?;
        statement.query_map([], read_volume)?.collect()
    }

    pub fn remove_local_volume(
        &self,
        name: &str,
        retire: impl FnOnce() -> std::io::Result<()>,
    ) -> rusqlite::Result<Option<bool>> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM volumes WHERE name = ?1)",
            [name],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let in_use = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM containers c, json_each(c.config, '$.HostConfig.Mounts') AS m
             WHERE c.status <> 'removed' AND json_extract(m.value, '$.Type') = 'volume'
                AND json_extract(m.value, '$.Source') = ?1)",
            [name], |row| row.get::<_, bool>(0),
        )?;
        if in_use {
            return Ok(Some(false));
        }
        transaction.execute("DELETE FROM volumes WHERE name = ?1", [name])?;
        retire().map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        transaction.commit()?;
        Ok(Some(true))
    }
}

fn read_volume(row: &Row<'_>) -> rusqlite::Result<VolumeRecord> {
    Ok(VolumeRecord {
        name: row.get(0)?,
        labels_json: row.get(1)?,
        created: row.get(2)?,
    })
}
