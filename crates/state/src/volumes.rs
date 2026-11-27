use rusqlite::{OptionalExtension, Row, params};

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
}

fn read_volume(row: &Row<'_>) -> rusqlite::Result<VolumeRecord> {
    Ok(VolumeRecord {
        name: row.get(0)?,
        labels_json: row.get(1)?,
        created: row.get(2)?,
    })
}
