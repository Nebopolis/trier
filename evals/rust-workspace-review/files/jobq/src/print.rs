use jobs_lib::{Job, Status};

/// Priority as the table shows it.
#[derive(Debug, Clone, Copy)]
enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

impl From<jobs_lib::Priority> for Priority {
    fn from(priority: jobs_lib::Priority) -> Self {
        match priority {
            jobs_lib::Priority::Low => Priority::Low,
            jobs_lib::Priority::Normal => Priority::Normal,
            jobs_lib::Priority::High => Priority::High,
            jobs_lib::Priority::Urgent => Priority::Urgent,
        }
    }
}

impl Priority {
    fn label(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "HIGH",
            Priority::Urgent => "URGENT",
        }
    }
}

fn status_text(job: &Job) -> String {
    match job.status() {
        Status::Waiting => "waiting".to_string(),
        Status::Running => format!("running on {}", job.worker.as_deref().unwrap_or("?")),
        Status::Passed => format!("passed in {}s", job.duration().unwrap_or(0)),
        Status::Failed => format!("failed, exit {}", job.exit.unwrap_or(-1)),
    }
}

/// Prints one row per job, in the order given.
pub fn table(jobs: &[&Job]) {
    println!("{:>5}  {:<8}  {:<32}  STATUS", "ID", "PRIORITY", "BRANCH");
    for job in jobs {
        println!(
            "{:>5}  {:<8}  {:<32}  {}",
            job.id,
            Priority::from(job.priority).label(),
            job.branch,
            status_text(job)
        );
    }
}
