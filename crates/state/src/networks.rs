use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use crate::Store;

pub struct NetworkRecord {
    pub id: String,
    pub name: String,
    pub labels_json: String,
}

pub struct EndpointRecord {
    pub network_id: String,
    pub network_name: String,
    pub address: u8,
    pub aliases_json: String,
}

pub enum AttachNetwork {
    Attached(EndpointRecord),
    Missing,
    Full,
}

pub enum RemoveNetwork {
    Removed,
    Missing,
    InUse,
}

impl Store {
    pub fn create_network(&self, id: &str, name: &str, labels: &str) -> rusqlite::Result<bool> {
        Ok(self.connection()?.execute(
            "INSERT INTO networks (id, name, labels_json) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO NOTHING",
            params![id, name, labels],
        )? == 1)
    }

    pub fn network(&self, identifier: &str) -> rusqlite::Result<Option<NetworkRecord>> {
        self.connection()?
            .query_row(
                "SELECT id, name, labels_json FROM networks WHERE name = ?1 OR id = ?1
                 ORDER BY name = ?1 DESC LIMIT 1",
                [identifier],
                read_network,
            )
            .optional()
    }

    pub fn networks(&self) -> rusqlite::Result<Vec<NetworkRecord>> {
        let connection = self.connection()?;
        let mut statement =
            connection.prepare("SELECT id, name, labels_json FROM networks ORDER BY name")?;
        statement.query_map([], read_network)?.collect()
    }

    pub fn network_exists(&self, id: &str) -> rusqlite::Result<bool> {
        self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM networks WHERE id = ?)",
            [id],
            |row| row.get(0),
        )
    }

    pub fn remove_network(&self, name: &str) -> rusqlite::Result<RemoveNetwork> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM networks WHERE name = ?1 OR id = ?1 ORDER BY name = ?1 DESC LIMIT 1",
                [name],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            return Ok(RemoveNetwork::Missing);
        };
        let in_use: bool = tx.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM network_endpoints e JOIN containers c ON c.id = e.container_id
                 WHERE e.network_id = ?1 AND c.status != 'removed'
             )",
            [&id],
            |row| row.get(0),
        )?;
        if in_use {
            return Ok(RemoveNetwork::InUse);
        }
        tx.execute("DELETE FROM networks WHERE id = ?", [&id])?;
        tx.commit()?;
        Ok(RemoveNetwork::Removed)
    }

    pub fn attach_network(
        &self,
        container_id: &str,
        network_name: &str,
        aliases_json: &str,
    ) -> rusqlite::Result<AttachNetwork> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let network_id: Option<String> = tx
            .query_row(
                "SELECT id FROM networks WHERE name = ?",
                [network_name],
                |row| row.get(0),
            )
            .optional()?;
        let Some(network_id) = network_id else {
            return Ok(AttachNetwork::Missing);
        };
        let mut occupied = [false; 256];
        {
            let mut statement = tx.prepare(
                "SELECT e.address FROM network_endpoints e JOIN containers c ON c.id = e.container_id
                 WHERE e.network_id = ? AND c.status != 'removed'",
            )?;
            let rows = statement.query_map([&network_id], |row| row.get::<_, u8>(0))?;
            for address in rows {
                occupied[usize::from(address?)] = true;
            }
        }
        let Some(address) = (2..=254).find(|address| !occupied[usize::from(*address)]) else {
            return Ok(AttachNetwork::Full);
        };
        tx.execute(
            "INSERT INTO network_endpoints (container_id, network_id, address, aliases_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![container_id, network_id, address, aliases_json],
        )?;
        tx.commit()?;
        Ok(AttachNetwork::Attached(EndpointRecord {
            network_id,
            network_name: network_name.to_owned(),
            address,
            aliases_json: aliases_json.to_owned(),
        }))
    }

    pub fn network_endpoint(&self, container_id: &str) -> rusqlite::Result<Option<EndpointRecord>> {
        self.connection()?
            .query_row(
                "SELECT n.id, n.name, e.address, e.aliases_json FROM network_endpoints e
                 JOIN networks n ON n.id = e.network_id WHERE e.container_id = ?",
                [container_id],
                |row| {
                    Ok(EndpointRecord {
                        network_id: row.get(0)?,
                        network_name: row.get(1)?,
                        address: row.get(2)?,
                        aliases_json: row.get(3)?,
                    })
                },
            )
            .optional()
    }

    pub fn network_names(&self, network_id: &str) -> rusqlite::Result<Vec<(String, String, u8)>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT c.name, e.aliases_json, e.address FROM network_endpoints e
             JOIN containers c ON c.id = e.container_id
             WHERE e.network_id = ? AND c.status = 'running' ORDER BY e.address",
        )?;
        statement
            .query_map([network_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect()
    }
}

fn read_network(row: &Row<'_>) -> rusqlite::Result<NetworkRecord> {
    Ok(NetworkRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        labels_json: row.get(2)?,
    })
}
