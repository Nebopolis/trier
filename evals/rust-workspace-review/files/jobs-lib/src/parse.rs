use std::fmt;
use std::str::FromStr;

use crate::{Job, Priority};

/// A line of the queue file that does not hold a valid job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub reason: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for ParseError {}

/// Reads one line of the queue file. Blank lines and comments hold no job.
pub(crate) fn parse_line(line_no: usize, line: &str) -> Result<Option<Job>, ParseError> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let err = |reason: String| ParseError { line: line_no, reason };

    let mut id = None;
    let mut branch = None;
    let mut priority = Priority::Normal;
    let mut worker = None;
    let mut started = None;
    let mut finished = None;
    let mut exit = None;

    for field in line.split_whitespace() {
        let (key, value) = field
            .split_once('=')
            .ok_or_else(|| err(format!("`{field}` is not key=value")))?;
        match key {
            "id" => id = Some(number(value).map_err(err)?),
            "branch" => branch = Some(value.to_string()),
            "priority" => {
                priority = value
                    .parse()
                    .map_err(|_| err(format!("unknown priority `{value}`")))?
            }
            "worker" => worker = Some(value.to_string()),
            "started" => started = Some(number(value).map_err(err)?),
            "finished" => finished = Some(number(value).map_err(err)?),
            "exit" => exit = Some(number(value).map_err(err)?),
            other => return Err(err(format!("unknown field `{other}`"))),
        }
    }

    let id = id.ok_or_else(|| err("missing id".to_string()))?;
    let branch = branch.ok_or_else(|| err("missing branch".to_string()))?;
    Ok(Some(Job {
        id,
        branch,
        priority,
        worker,
        started,
        finished,
        exit,
    }))
}

fn number<T: FromStr>(value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("`{value}` is not a number"))
}
