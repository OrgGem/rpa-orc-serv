//! Access to the original 23.4 SQL Server tables. No schema is created or changed here.

use orchestrator_sql::{Connection, Database, tiberius::Row};
use serde_json::Value;
use uuid::Uuid;

use crate::{JobCount, JobError, JobPriority, JobState, StopStrategy, jobs::StartInfo};

#[derive(Clone)]
pub struct SqlJobStore(Database);

#[derive(Default)]
pub struct JobQuery {
    pub id: Option<i64>,
    pub key: Option<Uuid>,
    pub state: Option<JobState>,
    pub release_name: Option<String>,
    pub sort: JobSort,
    pub descending: bool,
}

#[derive(Default)]
pub enum JobSort {
    #[default]
    Id,
    CreationTime,
    StartTime,
    EndTime,
}

const JOB_COLUMNS: &str = include_str!("sql/job_columns.sql");
const FROM_JOBS: &str = "FROM dbo.Jobs j
    JOIN dbo.Tenants t ON t.Id=j.TenantId AND t.[Key]=@P1 AND t.IsActive=1 AND t.IsDeleted=0
    JOIN dbo.OrganizationUnits f ON f.Id=j.OrganizationUnitId AND f.TenantId=t.Id AND f.IsActive=1 AND f.IsDeleted=0
    LEFT JOIN dbo.Releases r ON r.Id=j.ReleaseId AND r.TenantId=j.TenantId
    WHERE j.OrganizationUnitId=@P2 AND j.IsDeleted=0";

fn decode_rows(row: &Row) -> Result<Vec<Value>, JobError> {
    // SQL Server's scalar FOR JSON PATH subquery returns SQL NULL on an empty result.
    let Some(payload) = row.try_get::<&str, _>("payload")? else {
        return Ok(Vec::new());
    };
    serde_json::from_str(payload).map_err(|_| JobError::InvalidRecord)
}

impl SqlJobStore {
    pub fn new(db: Database) -> Self {
        Self(db)
    }

    pub async fn page(
        &self,
        tenant: &str,
        folder: i64,
        query: &JobQuery,
        skip: u32,
        top: u32,
        count: bool,
    ) -> Result<(Vec<Value>, Option<i64>), JobError> {
        let sort = match query.sort {
            JobSort::Id => "j.Id",
            JobSort::CreationTime => "j.CreationTime",
            JobSort::StartTime => "j.StartTime",
            JobSort::EndTime => "j.EndTime",
        };
        let dir = if query.descending { "DESC" } else { "ASC" };
        let order = if matches!(query.sort, JobSort::Id) {
            format!("{sort} {dir}")
        } else {
            format!("{sort} {dir}, j.Id {dir}")
        };
        let selection = format!(
            "{FROM_JOBS} AND (@P3 IS NULL OR j.Id=@P3) AND (@P4 IS NULL OR j.[Key]=@P4)
            AND (@P5 IS NULL OR j.State=@P5) AND (@P6 IS NULL OR r.Name=@P6)"
        );
        let sql=format!("SELECT CASE WHEN @P8=0 THEN N'[]' ELSE (SELECT {JOB_COLUMNS} {selection}
            ORDER BY {order} OFFSET @P7 ROWS FETCH NEXT (CASE WHEN @P8=0 THEN 1 ELSE @P8 END) ROWS ONLY
            FOR JSON PATH, INCLUDE_NULL_VALUES) END AS payload,
            CASE WHEN @P9=1 THEN (SELECT COUNT_BIG(*) {selection}) END AS total");
        let mut db = self.0.connect().await?;
        let row = db
            .query(
                sql,
                &[
                    &tenant,
                    &folder,
                    &query.id,
                    &query.key,
                    &query.state.map(|s| s as i32),
                    &query.release_name.as_deref(),
                    &i64::from(skip),
                    &i64::from(top),
                    &count,
                ],
            )
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        Ok((decode_rows(&row)?, row.try_get("total")?))
    }

    pub async fn get(&self, tenant: &str, folder: i64, id: i64) -> Result<Option<Value>, JobError> {
        let mut db = self.0.connect().await?;
        let sql = format!(
            "SELECT (SELECT {JOB_COLUMNS} {FROM_JOBS} AND j.Id=@P3 FOR JSON PATH, INCLUDE_NULL_VALUES) AS payload"
        );
        let row = db
            .query(sql, &[&tenant, &folder, &id])
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        Ok(decode_rows(&row)?.pop())
    }

    pub async fn list(
        &self,
        tenant: &str,
        folder: i64,
        skip: u32,
        top: u32,
    ) -> Result<Vec<Value>, JobError> {
        if top == 0 {
            return Ok(Vec::new());
        }
        let mut db = self.0.connect().await?;
        let sql = format!(
            "SELECT (SELECT {JOB_COLUMNS} {FROM_JOBS} ORDER BY j.Id OFFSET @P3 ROWS FETCH NEXT @P4 ROWS ONLY FOR JSON PATH, INCLUDE_NULL_VALUES) AS payload"
        );
        let row = db
            .query(sql, &[&tenant, &folder, &i64::from(skip), &i64::from(top)])
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        decode_rows(&row)
    }

    pub async fn count(&self, tenant: &str, folder: i64) -> Result<i64, JobError> {
        let mut db = self.0.connect().await?;
        let sql = format!("SELECT COUNT_BIG(*) AS total {FROM_JOBS}");
        let row = db
            .query(sql, &[&tenant, &folder])
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        row.try_get("total")?.ok_or(JobError::InvalidRecord)
    }

    pub async fn stats(&self, tenant: &str, folder: i64) -> Result<Vec<JobCount>, JobError> {
        let mut db = self.0.connect().await?;
        // The 23.4 statistics query filters ProcessType, and includes soft-deleted history.
        let rows = db.query(
            "SELECT j.State, COUNT_BIG(*) AS total FROM dbo.Jobs j
             JOIN dbo.Tenants t ON t.Id=j.TenantId AND t.[Key]=@P1 AND t.IsActive=1 AND t.IsDeleted=0
             JOIN dbo.OrganizationUnits f ON f.Id=j.OrganizationUnitId AND f.TenantId=t.Id AND f.IsDeleted=0 AND f.IsActive=1
             WHERE j.OrganizationUnitId=@P2 AND j.ProcessType=1 GROUP BY j.State",
            &[&tenant, &folder],
        ).await?.into_first_result().await?;
        let mut counts = [0_i64; JobState::ALL.len()];
        for row in rows {
            if let Some(index) = row.try_get::<i32, _>("State")?
                && let Some(count) = counts.get_mut(index as usize)
            {
                *count = row.try_get("total")?.ok_or(JobError::InvalidRecord)?;
            }
        }
        Ok(JobCount::ORDER
            .into_iter()
            .map(|state| {
                let count = counts[state as usize];
                JobCount {
                    title: state,
                    count,
                    has_permissions: count != -1,
                }
            })
            .collect())
    }

    pub async fn start_jobs(
        &self,
        tenant: &str,
        folder: i64,
        value: &Value,
    ) -> Result<Vec<Value>, JobError> {
        let mut db = self.0.connect().await?;
        Self::start_jobs_on(&mut db, tenant, folder, value, None).await
    }

    /// The scheduler holds its schedule lock on this connection until admission commits.
    pub async fn start_jobs_on(
        db: &mut Connection,
        tenant: &str,
        folder: i64,
        value: &Value,
        schedule: Option<(i64, i32)>,
    ) -> Result<Vec<Value>, JobError> {
        let info = StartInfo::parse(value)?;
        let batch = info
            .batch_execution_key
            .unwrap_or_else(Uuid::new_v4)
            .to_string();
        let release = info.release_key.to_string();
        let priority = info.job_priority.map(|p| match p {
            JobPriority::Low => -1,
            JobPriority::Normal => 0,
            JobPriority::High => 1,
        });
        let sql = format!(
            "{} SET @payload=(SELECT {JOB_COLUMNS} {FROM_JOBS} AND j.Id IN (SELECT Id FROM @created)
               ORDER BY j.Id FOR JSON PATH, INCLUDE_NULL_VALUES);
             COMMIT TRANSACTION; SELECT 0 AS status, @payload AS payload;
             END TRY BEGIN CATCH IF XACT_STATE()<>0 ROLLBACK TRANSACTION; THROW; END CATCH;",
            include_str!("sql/start.sql")
        );
        let row = db
            .query(
                sql,
                &[
                    &tenant,
                    &folder,
                    &release,
                    &batch,
                    &info.jobs_count,
                    &priority,
                    &info.specific_priority_value,
                    &info.input_arguments.as_deref(),
                    &info.reference.as_deref(),
                    &info.resume_on_same_context,
                    &schedule.map(|(id, _)| id),
                    &schedule.map_or(0, |(_, source)| source),
                ],
            )
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        match row.try_get::<i32, _>("status")? {
            Some(0) => decode_rows(&row),
            Some(1) => Err(JobError::ReleaseNotFound),
            Some(2) => Err(JobError::Unsupported(
                "this release configuration for unattended job admission".into(),
            )),
            Some(3) => Err(JobError::Invalid(
                "Combined InputArguments exceed 10000 characters.".into(),
            )),
            _ => Err(JobError::InvalidRecord),
        }
    }

    pub async fn restart_job(
        &self,
        tenant: &str,
        folder: i64,
        id: i64,
    ) -> Result<Value, JobError> {
        let mut db = self.0.connect().await?;
        let row = db
            .query(
                "SELECT j.State, r.[Key] AS ReleaseKey, j.InputArguments, j.JobPriority,
                        j.SpecificPriorityValue, j.Reference, j.ResumeOnSameContext
                 FROM dbo.Jobs j
                 JOIN dbo.Tenants t ON t.Id = j.TenantId AND t.[Key] = @P1 AND t.IsActive = 1 AND t.IsDeleted = 0
                 JOIN dbo.Releases r ON r.Id = j.ReleaseId AND r.TenantId = j.TenantId AND r.IsDeleted = 0
                 WHERE j.OrganizationUnitId = @P2 AND j.Id = @P3 AND j.IsDeleted = 0",
                &[&tenant, &folder, &id],
            )
            .await?
            .into_row()
            .await?
            .ok_or(JobError::NotFound)?;
        let raw_state = row.try_get::<i32, _>("State")?.ok_or(JobError::InvalidRecord)?;
        if !matches!(raw_state, 4..=6) {
            let state = *JobState::ALL
                .get(raw_state as usize)
                .ok_or(JobError::InvalidRecord)?;
            return Err(JobError::InvalidState {
                state,
                strategy: StopStrategy::SoftStop,
            });
        }
        let release_key: Uuid = row
            .try_get("ReleaseKey")?
            .ok_or(JobError::InvalidRecord)?;
        let mut info = serde_json::json!({
            "ReleaseKey": release_key,
            "Strategy": "ModernJobsCount",
            "JobsCount": 1,
            "ResumeOnSameContext": row.try_get::<bool, _>("ResumeOnSameContext")?.unwrap_or(false),
        });
        if let Some(args) = row.try_get::<&str, _>("InputArguments")?.filter(|s| !s.is_empty()) {
            info["InputArguments"] = serde_json::json!(args);
        }
        if let Some(p) = row.try_get::<i32, _>("JobPriority")? {
            info["JobPriority"] = serde_json::json!(match p {
                -1 => "Low",
                1 => "High",
                _ => "Normal",
            });
        }
        if let Some(sp) = row.try_get::<i32, _>("SpecificPriorityValue")? {
            info["SpecificPriorityValue"] = serde_json::json!(sp);
        }
        if let Some(rf) = row.try_get::<&str, _>("Reference")?.filter(|s| !s.is_empty()) {
            info["Reference"] = serde_json::json!(rf);
        }
        let mut started = self.start_jobs(tenant, folder, &info).await?;
        started.pop().ok_or(JobError::InvalidRecord)
    }

    pub async fn stop_job(
        &self,
        tenant: &str,
        folder: i64,
        id: i64,
        strategy: StopStrategy,
    ) -> Result<(), JobError> {
        self.stop(tenant, folder, &[id], strategy, true).await
    }

    pub async fn stop_jobs(
        &self,
        tenant: &str,
        folder: i64,
        ids: &[i64],
        strategy: StopStrategy,
    ) -> Result<(), JobError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.stop(tenant, folder, ids, strategy, false).await
    }

    async fn stop(
        &self,
        tenant: &str,
        folder: i64,
        ids: &[i64],
        strategy: StopStrategy,
        strict: bool,
    ) -> Result<(), JobError> {
        let json = serde_json::to_string(ids).map_err(|_| JobError::InvalidRecord)?;
        let mode: i32 = match strategy {
            StopStrategy::SoftStop => 1,
            StopStrategy::Kill => 2,
        };
        let mut db = self.0.connect().await?;
        let row = db
            .query(
                include_str!("sql/stop.sql"),
                &[&tenant, &folder, &json, &mode, &strict],
            )
            .await?
            .into_row()
            .await?
            .ok_or(JobError::InvalidRecord)?;
        match row.try_get::<i32, _>("status")? {
            Some(0) => Ok(()),
            Some(1) => Err(JobError::NotFound),
            Some(2) => {
                let raw = row
                    .try_get::<i32, _>("state")?
                    .ok_or(JobError::InvalidRecord)?;
                let state = *JobState::ALL
                    .get(raw as usize)
                    .ok_or(JobError::InvalidRecord)?;
                Err(JobError::InvalidState { state, strategy })
            }
            _ => Err(JobError::InvalidRecord),
        }
    }
}
