use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use crate::parse::{parse_line, ParseError};
use crate::Job;

/// The jobs of one queue file, keyed by id.
#[derive(Debug, Default)]
pub struct Queue {
    jobs: BTreeMap<u32, Job>,
}

/// A queue file that could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    Read(io::Error),
    Parse(ParseError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Read(err) => write!(f, "cannot read queue file: {err}"),
            LoadError::Parse(err) => write!(f, "bad queue file: {err}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<ParseError> for LoadError {
    fn from(err: ParseError) -> Self {
        LoadError::Parse(err)
    }
}

impl Queue {
    /// Loads the queue file at `path`.
    pub fn load(path: &Path) -> Result<Queue, LoadError> {
        let text = fs::read_to_string(path).map_err(LoadError::Read)?;
        Ok(Queue::parse(&text)?)
    }

    /// Reads a queue from the text of a queue file.
    pub fn parse(text: &str) -> Result<Queue, ParseError> {
        let mut queue = Queue::default();
        for (index, line) in text.lines().enumerate() {
            if let Some(job) = parse_line(index + 1, line)? {
                queue.push(job);
            }
        }
        Ok(queue)
    }

    /// Adds a job. Returns false when the queue already holds a job with its id.
    pub fn push(&mut self, job: Job) -> bool {
        if self.jobs.contains_key(&job.id) {
            return false;
        }
        self.jobs.insert(job.id, job);
        true
    }

    /// The number of jobs in the queue.
    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    /// Whether the queue holds no jobs.
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Takes the jobs out of the queue, in id order.
    pub fn into_jobs(self) -> impl Iterator<Item = Job> {
        self.jobs.into_values()
    }

    /// Jobs in the order workers take them: release branches first, then
    /// highest priority, then lowest id.
    pub fn ordered(&self) -> Vec<&Job> {
        let mut jobs: Vec<&Job> = self.jobs.values().collect();
        jobs.sort_by(|a, b| {
            b.is_release()
                .cmp(&a.is_release())
                .then(b.priority.cmp(&a.priority))
                .then(a.id.cmp(&b.id))
        });
        jobs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_jobs_run_first_then_by_priority() {
        let queue = Queue::parse(
            "id=1 branch=main priority=urgent\n\
             id=2 branch=release/1.0 priority=low\n\
             id=3 branch=feature/x priority=high\n",
        )
        .unwrap();
        let ids: Vec<u32> = queue.ordered().iter().map(|job| job.id).collect();
        assert_eq!(ids, [2, 1, 3]);
    }

    #[test]
    fn bad_line_reports_its_number() {
        let err = Queue::parse("# header\nid=1 branch=main\nid=x branch=main\n").unwrap_err();
        assert_eq!(err.line, 3);
    }
}
