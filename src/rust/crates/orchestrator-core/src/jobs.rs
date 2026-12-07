use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[repr(i32)]
pub enum JobState {
    Pending,
    Running,
    Stopping,
    Terminating,
    Faulted,
    Successful,
    Stopped,
    Suspended,
    Resumed,
}

impl JobState {
    pub const ALL: [Self; 9] = [
        Self::Pending,
        Self::Running,
        Self::Stopping,
        Self::Terminating,
        Self::Faulted,
        Self::Successful,
        Self::Stopped,
        Self::Suspended,
        Self::Resumed,
    ];

    pub const fn is_canceling(self) -> bool {
        matches!(self, Self::Stopping | Self::Terminating)
    }

    pub const fn is_executing(self) -> bool {
        matches!(self, Self::Running | Self::Stopping | Self::Terminating)
    }

    pub const fn is_final(self) -> bool {
        matches!(self, Self::Successful | Self::Faulted | Self::Stopped)
    }

    pub const fn is_runnable(self) -> bool {
        matches!(self, Self::Pending | Self::Resumed)
    }

    pub const fn is_uncompleted(self) -> bool {
        self.is_runnable() || self.is_executing()
    }

    // The repository finishes these states immediately, setting both StartTime and EndTime.
    pub const fn stops_immediately(self) -> bool {
        matches!(self, Self::Pending | Self::Suspended | Self::Resumed)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum StopStrategy {
    SoftStop,
    Kill,
}

impl StopStrategy {
    pub const fn can_stop(self, state: JobState, force: bool) -> bool {
        state.stops_immediately()
            || matches!(state, JobState::Running)
            || (matches!(state, JobState::Stopping) && (matches!(self, Self::Kill) || force))
            || (matches!(state, JobState::Terminating) && force)
    }

    pub const fn next_state(
        self,
        current: JobState,
        force: bool,
        set_faulted: bool,
    ) -> Option<JobState> {
        if !self.can_stop(current, force) {
            return None;
        }
        if current.stops_immediately() || force {
            return Some(if set_faulted {
                JobState::Faulted
            } else {
                JobState::Stopped
            });
        }
        Some(match self {
            Self::SoftStop => JobState::Stopping,
            Self::Kill => JobState::Terminating,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum JobPriority {
    Low,
    #[default]
    Normal,
    High,
}

impl JobPriority {
    pub const fn specific_value(self) -> i32 {
        match self {
            Self::Low => 25,
            Self::Normal => 45,
            Self::High => 65,
        }
    }

    pub const fn from_specific_value(value: Option<i32>) -> Self {
        match value {
            Some(..=25) => Self::Low,
            Some(65..) => Self::High,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobCount {
    pub title: JobState,
    pub count: i64,
    pub has_permissions: bool,
}

impl JobCount {
    pub(crate) const ORDER: [JobState; 9] = [
        JobState::Successful,
        JobState::Faulted,
        JobState::Stopped,
        JobState::Running,
        JobState::Pending,
        JobState::Stopping,
        JobState::Terminating,
        JobState::Suspended,
        JobState::Resumed,
    ];
}

#[derive(Debug, Error)]
pub enum JobError {
    #[error("{0}")]
    Invalid(String),
    #[error("This Rust service does not support {0}.")]
    Unsupported(String),
    #[error("Job does not exist.")]
    NotFound,
    #[error("Release does not exist in this folder.")]
    ReleaseNotFound,
    #[error("Cannot {action} a job with status {state:?}. This can only be applied to Running, Pending or Stopping jobs.", action = if matches!(strategy, StopStrategy::SoftStop) { "cancel" } else { "terminate" })]
    InvalidState {
        state: JobState,
        strategy: StopStrategy,
    },
    #[error("The SQL Server connection failed.")]
    SqlConnection(#[from] orchestrator_sql::DbError),
    #[error("The SQL Server job operation failed.")]
    SqlCommand(#[from] orchestrator_sql::tiberius::error::Error),
    #[error("The jobs database contains an invalid record.")]
    InvalidRecord,
}

impl JobError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Invalid(_) => 400,
            Self::NotFound | Self::ReleaseNotFound => 404,
            Self::InvalidState { .. } => 409,
            Self::Unsupported(_) => 501,
            Self::SqlConnection(_) | Self::SqlCommand(_) | Self::InvalidRecord => 500,
        }
    }

    pub fn code(&self) -> Option<u32> {
        match self {
            Self::NotFound => Some(1002),
            Self::InvalidState {
                strategy: StopStrategy::SoftStop,
                ..
            } => Some(1658),
            Self::InvalidState {
                strategy: StopStrategy::Kill,
                ..
            } => Some(1659),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct StartInfo {
    pub release_key: Uuid,
    strategy: String,
    pub jobs_count: i32,
    source: Option<String>,
    runtime_type: Option<String>,
    pub job_priority: Option<JobPriority>,
    pub specific_priority_value: Option<i32>,
    pub input_arguments: Option<String>,
    pub reference: Option<String>,
    pub batch_execution_key: Option<Uuid>,
    #[serde(default)]
    pub resume_on_same_context: bool,
    #[serde(flatten)]
    remaining: Map<String, Value>,
}

impl StartInfo {
    pub fn parse(value: &Value) -> Result<Self, JobError> {
        let result: Self = serde_json::from_value(value.clone())
            .map_err(|error| JobError::Invalid(error.to_string()))?;
        if result.strategy != "ModernJobsCount" {
            return Err(JobError::Unsupported(format!(
                "start strategy {}",
                result.strategy
            )));
        }
        if !(1..=10_000).contains(&result.jobs_count) {
            return Err(JobError::Invalid("Invalid JobsCount".into()));
        }
        if result.source.as_deref().unwrap_or("Manual") != "Manual"
            || result.runtime_type.as_deref().unwrap_or("Unattended") != "Unattended"
        {
            return Err(JobError::Unsupported(
                "this source or runtime for ModernJobsCount".into(),
            ));
        }
        for (key, value) in &result.remaining {
            // These fields can be present with their defaults in generated API clients.
            let default = match key.as_str() {
                "RobotIds" | "MachineSessionIds" | "MachineRobots" => {
                    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
                }
                "NoOfRobots" => value.as_i64() == Some(0),
                "RunAsMe" | "RequiresUserInteraction" => {
                    value.is_null() || value.as_bool() == Some(false)
                }
                _ => false,
            };
            if !default {
                return Err(JobError::Unsupported(format!("start option {key}")));
            }
        }
        if result
            .specific_priority_value
            .is_some_and(|p| !(1..=100).contains(&p))
        {
            return Err(JobError::Invalid(
                "SpecificPriorityValue must be between 1 and 100.".into(),
            ));
        }
        if result
            .reference
            .as_ref()
            .is_some_and(|s| s.encode_utf16().count() > 128)
        {
            return Err(JobError::Invalid(
                "Reference exceeds 128 characters.".into(),
            ));
        }
        if let Some(args) = result.input_arguments.as_deref()
            && !args.is_empty()
            && (args.encode_utf16().count() > 10_000
                || !serde_json::from_str::<Value>(args).is_ok_and(|v| v.is_object()))
        {
            return Err(JobError::Invalid(
                "InputArguments must contain a JSON object of at most 10000 characters.".into(),
            ));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modern_count_agrees_with_original_validator() {
        let cases: Value =
            serde_json::from_str(include_str!("../tests/reference-23.4.json")).unwrap();
        for case in cases["starts"].as_array().unwrap() {
            let value = json!({
                "ReleaseKey": "00000000-0000-4000-8000-000000000031",
                "Strategy": "ModernJobsCount", "JobsCount": case["count"]
            });
            assert_eq!(
                StartInfo::parse(&value).is_ok(),
                case["valid"].as_bool().unwrap()
            );
        }
    }
}
