mod print;

use std::path::PathBuf;
use std::process::ExitCode;

use jobs_lib::{Queue, Status};

const USAGE: &str = "usage: jobq <queue-file> [--merge <queue-file>] [--releases] [--running]";

struct Args {
    queue: PathBuf,
    merge: Option<PathBuf>,
    releases: bool,
    running: bool,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut queue = None;
    let mut merge = None;
    let mut releases = false;
    let mut running = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--merge" => {
                let path = args.next().ok_or("--merge needs a queue file")?;
                merge = Some(PathBuf::from(path));
            }
            "--releases" => releases = true,
            "--running" => running = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            path if queue.is_none() => queue = Some(PathBuf::from(path)),
            extra => return Err(format!("unexpected argument {extra}")),
        }
    }
    let queue = queue.ok_or("missing queue file")?;
    Ok(Args {
        queue,
        merge,
        releases,
        running,
    })
}

fn run(args: &Args) -> Result<(), String> {
    let mut queue =
        Queue::load(&args.queue).map_err(|err| format!("{}: {err}", args.queue.display()))?;

    if let Some(extra) = &args.merge {
        let other = Queue::load(extra).map_err(|err| format!("{}: {err}", extra.display()))?;
        for job in other.into_jobs() {
            let id = job.id;
            if !queue.push(job) {
                return Err(format!(
                    "job {id} in {} is already in {}",
                    extra.display(),
                    args.queue.display()
                ));
            }
        }
    }

    let jobs: Vec<_> = queue
        .ordered()
        .into_iter()
        .filter(|job| !args.releases || job.branch.starts_with("release/"))
        .filter(|job| !args.running || job.status() == Status::Running)
        .collect();

    if jobs.is_empty() {
        println!("no jobs");
    } else {
        print::table(&jobs);
    }
    Ok(())
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("jobq: {msg}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("jobq: {msg}");
            ExitCode::FAILURE
        }
    }
}
