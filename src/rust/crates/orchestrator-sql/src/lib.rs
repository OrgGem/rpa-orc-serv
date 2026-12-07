//! Connections to an existing UiPath SQL Server schema. Opening a connection never runs migrations.
use std::{env, io, sync::Arc, time::Duration};
pub use tiberius;
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};
mod access;
pub use access::{
    Folder, FolderSelector, folder_context, has_folder_permission, has_tenant_permission,
    list_effective_permissions, resolve_folder,
};

pub type Connection = tiberius::Client<Compat<TcpStream>>;

#[derive(thiserror::Error, Debug)]
pub enum DbError {
    #[error("SQL connection string environment variable is missing")]
    MissingSetting,
    #[error("invalid SQL connection configuration")]
    InvalidConfiguration,
    #[error("A required field is absent from the 23.4 schema")]
    InvalidRow,
    #[error("SQL Server connection failed")]
    Network(#[from] io::Error),
    #[error("SQL Server operation failed")]
    Sql(#[from] tiberius::error::Error),
    #[error("SQL Server connection timed out")]
    Timeout,
}

#[derive(Clone)]
pub struct Database(Arc<tiberius::Config>);

impl Database {
    pub fn new(ado_string: &str) -> Result<Self, DbError> {
        if ado_string.trim().is_empty() {
            return Err(DbError::InvalidConfiguration);
        }
        let config = tiberius::Config::from_ado_string(ado_string)
            .map_err(|_| DbError::InvalidConfiguration)?;
        Ok(Self(Arc::new(config)))
    }
    pub fn from_env(var_name: &str) -> Result<Self, DbError> {
        Self::new(&env::var(var_name).map_err(|_| DbError::MissingSetting)?)
    }
    pub async fn connect(&self) -> Result<Connection, DbError> {
        tokio::time::timeout(Duration::from_secs(15), async {
            let socket = TcpStream::connect(self.0.get_addr()).await?;
            socket.set_nodelay(true)?;
            let mut connection = Connection::connect((*self.0).clone(), socket.compat_write()).await?;
            connection.simple_query("SET XACT_ABORT ON; SET ANSI_NULLS ON; SET ANSI_WARNINGS ON; SET ANSI_PADDING ON; SET ARITHABORT ON; SET CONCAT_NULL_YIELDS_NULL ON; SET QUOTED_IDENTIFIER ON; SET NUMERIC_ROUNDABORT OFF;")
                .await?.into_results().await?;
            Ok(connection)
        }).await.map_err(|_| DbError::Timeout)?
    }
}
