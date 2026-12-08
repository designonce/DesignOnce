/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fuzzes one of golf's file readers for a set time, or reads given files once with `--replay`.
//! Exits with 1 at the first panic or read that takes too long, and saves its input.

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use clap::Parser;
use golf_fuzz::Outcome;
use golf_fuzz::Runner;
use golf_fuzz::Seed;
use golf_fuzz::Target;
use golf_fuzz::mutate;

#[derive(Parser)]
struct Args {
    target: Target,
    /// How long to fuzz, in seconds.
    #[arg(long, default_value_t = 60)]
    seconds: u64,
    /// The longest one read may take, in seconds, before it counts as a hang.
    #[arg(long, default_value_t = 10)]
    timeout: u64,
    /// The seed of the random changes; the same seed and corpus give the same inputs.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Threads that fuzz at once, each with its own random changes.
    #[arg(long, default_value_t = 1)]
    jobs: u64,
    /// Folders of seed files; golf_test_data's corpus when none is given.
    #[arg(long)]
    corpus: Vec<PathBuf>,
    /// The largest seed file used, in bytes. Defaults to 64 KiB for targets that build parts and
    /// 4 MiB for the others.
    #[arg(long)]
    max_seed_bytes: Option<usize>,
    /// Where a failing input is saved; a `golf-fuzz` folder in the system's temporary folder when
    /// not given.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Reads these files once each instead of fuzzing.
    #[arg(long, num_args = 1..)]
    replay: Vec<PathBuf>,
}

/// Changes applied to a seed for one input: from 1 to this many.
const MOST_CHANGES: usize = 8;

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("golf-fuzz: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Args) -> anyhow::Result<ExitCode> {
    let timeout = Duration::from_secs(args.timeout);
    let out = args
        .out
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("golf-fuzz"));
    fs::create_dir_all(&out)?;
    if !args.replay.is_empty() {
        let runner = Runner::new(args.target);
        for path in &args.replay {
            let outcome = runner.run(fs::read(path)?, timeout);
            println!("{}: {outcome:?}", path.display());
            if outcome != Outcome::Read {
                return Ok(ExitCode::FAILURE);
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let corpus = match args.corpus.is_empty() {
        true => vec![golf_test_data::data_dir()],
        false => args.corpus.clone(),
    };
    let max = args
        .max_seed_bytes
        .unwrap_or(match args.target.builds_parts() {
            true => 64 << 10,
            false => 4 << 20,
        });
    let seeds = args.target.seeds(&corpus, max)?;
    anyhow::ensure!(!seeds.is_empty(), "no seed files for {:?}", args.target);
    println!(
        "{:?}: {} seeds, {} s, {} jobs",
        args.target,
        seeds.len(),
        args.seconds,
        args.jobs
    );
    let runner = Runner::new(args.target);
    for seed in &seeds {
        if let Some(code) = check(&runner, &seed.bytes, timeout, &out, "seed")? {
            println!("the seed {} fails", seed.name);
            return Ok(code);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(args.seconds);
    let jobs = (0..args.jobs.max(1))
        .map(|job| {
            let seeds = seeds.clone();
            let out = out.clone();
            let target = args.target;
            let seed = args.seed.wrapping_add(job);
            thread::spawn(move || fuzz(target, &seeds, seed, deadline, timeout, &out))
        })
        .collect::<Vec<_>>();
    let mut code = ExitCode::SUCCESS;
    let mut reads = 0;
    for job in jobs {
        let (done, failed) = job
            .join()
            .map_err(|_| anyhow::anyhow!("a fuzzing thread panicked"))??;
        reads += done;
        if let Some(failed) = failed {
            code = failed;
        }
    }
    println!("{reads} inputs read");
    Ok(code)
}

/// Reads changed seeds until `deadline` or the first failure. Gives the number of inputs read and
/// the exit code of a failure.
fn fuzz(
    target: Target,
    seeds: &[Seed],
    seed: u64,
    deadline: Instant,
    timeout: Duration,
    out: &std::path::Path,
) -> anyhow::Result<(u64, Option<ExitCode>)> {
    let runner = Runner::new(target);
    let mut rng = mutate::Rng::new(seed);
    let mut reads = 0;
    let name = format!("job-{seed}");
    while Instant::now() < deadline {
        let start = &seeds[rng.below(seeds.len())].bytes;
        let mut input = start.clone();
        for _ in 0..=rng.below(MOST_CHANGES) {
            let other = &seeds[rng.below(seeds.len())].bytes;
            mutate::mutate(&mut input, other, &mut rng);
        }
        // Inputs only grow by copies of their own or another seed's bytes.
        input.truncate(start.len() * 2 + 4096);
        if let Some(code) = check(&runner, &input, timeout, out, &name)? {
            return Ok((reads, Some(code)));
        }
        reads += 1;
    }
    Ok((reads, None))
}

/// Reads `input`, first saving it as `<name>-last` in `out` so an input that aborts the process
/// is kept too. Saves a failing input as `<name>-<panic|hang>` and gives exit code 1.
fn check(
    runner: &Runner,
    input: &[u8],
    timeout: Duration,
    out: &std::path::Path,
    name: &str,
) -> anyhow::Result<Option<ExitCode>> {
    fs::write(out.join(format!("{name}-last")), input)?;
    let failure = match runner.run(input.to_vec(), timeout) {
        Outcome::Read => return Ok(None),
        Outcome::Panicked(message) => ("panic", message),
        Outcome::TimedOut => ("hang", format!("no result in {} s", timeout.as_secs())),
    };
    let path = out.join(format!("{name}-{}", failure.0));
    fs::write(&path, input)?;
    println!(
        "{}: {} (input saved to {})",
        failure.0,
        failure.1,
        path.display()
    );
    Ok(Some(ExitCode::FAILURE))
}
