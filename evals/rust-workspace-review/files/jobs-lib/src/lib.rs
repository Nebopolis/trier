//! Loads the CI scheduler's queue file and orders its jobs for workers.

mod parse;
mod queue;

pub use parse::ParseError;
pub use queue::{LoadError, Queue};

use std::fmt;
use std::str::FromStr;

/// How soon a job should run, relative to other jobs of the same kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

/// A priority name the queue file does not define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownPriority;

impl FromStr for Priority {
    type Err = UnknownPriority;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "low" => Ok(Priority::Low),
            "normal" => Ok(Priority::Normal),
            "high" => Ok(Priority::High),
            "urgent" => Ok(Priority::Urgent),
            _ => Err(UnknownPriority),
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Urgent => "urgent",
        };
        f.write_str(name)
    }
}

/// Where a job is in its run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Running,
    Passed,
    Failed,
}

/// One build in the queue.
#[derive(Debug, Clone)]
pub struct Job {
    pub id: u32,
    pub branch: String,
    pub priority: Priority,
    pub worker: Option<String>,
    pub started: Option<u64>,
    pub finished: Option<u64>,
    pub exit: Option<i32>,
}

impl Job {
    /// The job's status, from the fields the scheduler wrote.
    pub fn status(&self) -> Status {
        match (&self.worker, self.started, self.finished, self.exit) {
            (None, None, None, None) => Status::Waiting,
            (Some(_), Some(_), None, None) => Status::Running,
            (Some(_), Some(_), Some(_), Some(0)) => Status::Passed,
            (Some(_), Some(_), Some(_), Some(_)) => Status::Failed,
            _ => Status::Waiting,
        }
    }

    /// Whether the job builds a release branch.
    pub fn is_release(&self) -> bool {
        self.branch.starts_with("release")
    }

    /// Seconds the job ran, once it has finished.
    pub fn duration(&self) -> Option<u64> {
        match (self.started, self.finished) {
            (Some(started), Some(finished)) => Some(finished.saturating_sub(started)),
            _ => None,
        }
    }
}
