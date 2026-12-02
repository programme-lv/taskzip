use taskzip::assist::{self, Provider};
use taskzip::check;
use taskzip::config;
use taskzip::convert;
use taskzip::exec;
use taskzip::generate;
use taskzip::import;
use taskzip::measure;
use taskzip::package;
use taskzip::progress;

use anyhow::{bail, Context, Result};
use chrono::{Datelike, Local};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use dialoguer::{Input, Password, Select};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "taskzip", about = "TaskZip package tooling")]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(ValueEnum, Clone)]
enum ExternalFormat {
    Lio2024,
}

impl std::fmt::Display for ExternalFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.to_possible_value().unwrap().get_name())
    }
}

#[derive(ValueEnum, Clone, Copy)]
enum LioStage {
    School,
    Municipal,
    National,
    Selection,
}

impl std::fmt::Display for LioStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.to_possible_value().unwrap().get_name())
    }
}

#[derive(ValueEnum, Clone, Copy, PartialEq)]
enum LioDivision {
    Junior,
    Senior,
}

impl std::fmt::Display for LioDivision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.to_possible_value().unwrap().get_name())
    }
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Convert a directory to .zip or a .zip to a directory in place")]
    Convert { input: PathBuf },
    #[command(about = "Store an AI provider API key in the taskzip config file")]
    Configure {
        #[arg(value_enum, help = "Provider to configure; prompts when omitted")]
        provider: Option<Provider>,
        #[arg(long, help = "API key; prompts without echo when omitted")]
        api_key: Option<String>,
        #[arg(long, help = "Model id; defaults to the provider default")]
        model: Option<String>,
    },
    #[command(about = "Generate shell completion scripts")]
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
    #[command(about = "Validate package structure and metadata without running task code")]
    Check {
        #[arg(default_value = ".")]
        package: PathBuf,
    },
    #[command(about = "Generate inputs, generate answers, or validate tests")]
    Tests {
        #[command(subcommand)]
        cmd: TestsCommand,
    },
    #[command(about = "Convert an external task package into TaskZip")]
    Import {
        #[arg(value_enum)]
        format: ExternalFormat,
        src: PathBuf,
        dest: PathBuf,
        #[arg(
            long,
            value_enum,
            help = "AI provider override (default: config, then TASKZIP_PROVIDER)"
        )]
        provider: Option<Provider>,
        #[arg(long)]
        skip_ai_import: bool,
        #[arg(long, value_parser = parse_lio_year)]
        year: Option<i32>,
        #[arg(long, value_enum)]
        stage: Option<LioStage>,
        #[arg(long, value_enum)]
        division: Vec<LioDivision>,
        #[arg(long, help = "Comma-separated task authors; empty allowed")]
        authors: Option<String>,
    },
    #[command(about = "Run check, validator, solutions, and compare expected solution scores")]
    Verify {
        #[arg(default_value = ".")]
        package: PathBuf,
        #[arg(long, help = "Verify only this solution filename")]
        solution: Option<String>,
        #[arg(
            long = "model-solution",
            help = "Verify this solution first and require full marks"
        )]
        model_solution: Option<String>,
        #[arg(
            long,
            default_value_t = 0,
            help = "Parallel test jobs; 0 uses available CPUs"
        )]
        jobs: usize,
        #[arg(long, help = "Do not read or write measured-result cache")]
        no_cache: bool,
    },
    #[command(about = "Measure solution scores by running official tests")]
    Score {
        #[arg(default_value = ".")]
        package: PathBuf,
        #[arg(long, help = "Write measured scores to task.toml")]
        write: bool,
        #[arg(long, help = "Measure only this solution filename")]
        solution: Option<String>,
        #[arg(long = "model-solution", help = "Measure this solution first")]
        model_solution: Option<String>,
        #[arg(
            long,
            default_value_t = 0,
            help = "Parallel test jobs; 0 uses available CPUs"
        )]
        jobs: usize,
        #[arg(long, help = "Do not read or write measured-result cache")]
        no_cache: bool,
    },
}

#[derive(Subcommand)]
enum TestsCommand {
    #[command(about = "Build inputs from testspec/tests.txt using generator or manual cases")]
    Generate {
        #[arg(default_value = ".")]
        package: PathBuf,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        force: bool,
        #[arg(long, default_value = ".taskzip/generated")]
        out: PathBuf,
        #[arg(long, default_value_t = 60)]
        timeout: u64,
    },
    #[command(about = "Run the model solution to write answer files for generated inputs")]
    Answers {
        #[arg(default_value = ".")]
        package: PathBuf,
        #[arg(
            long = "in",
            default_value = ".taskzip/generated",
            help = "Directory with NNNi.txt inputs"
        )]
        input: PathBuf,
        #[arg(long, help = "Directory for NNNo.txt answers; defaults to --in")]
        out: Option<PathBuf>,
        #[arg(long, help = "Read inputs from and write answers to package tests/")]
        write: bool,
        #[arg(long, help = "Registered solution filename under solutions/")]
        solution: Option<String>,
        #[arg(long = "model-solution", help = "Registered model solution filename")]
        model_solution: Option<String>,
    },
    #[command(about = "Run testspec/validator.cpp, when present, on every official input")]
    Validate {
        #[arg(default_value = ".")]
        package: PathBuf,
        #[arg(
            long,
            default_value_t = 0,
            help = "Parallel test jobs; 0 uses available CPUs"
        )]
        jobs: usize,
        #[arg(long, help = "Do not read or write measured-result cache")]
        no_cache: bool,
    },
}

struct LioImportOptions {
    provider: Option<Provider>,
    skip_ai_import: bool,
    year: Option<i32>,
    stage: Option<LioStage>,
    divisions: Vec<LioDivision>,
    authors: Option<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Convert { input } => run_convert(input),
        Command::Configure {
            provider,
            api_key,
            model,
        } => run_configure(provider, api_key, model),
        Command::Completions { shell } => run_completions(shell),
        Command::Check { package } => run_check(package),
        Command::Tests { cmd } => run_tests(cmd),
        Command::Verify {
            package,
            solution,
            model_solution,
            jobs,
            no_cache,
        } => run_verify(package, solution, model_solution, jobs, no_cache),
        Command::Score {
            package,
            write,
            solution,
            model_solution,
            jobs,
            no_cache,
        } => run_score(package, write, solution, model_solution, jobs, no_cache),
        Command::Import {
            format,
            src,
            dest,
            provider,
            skip_ai_import,
            year,
            stage,
            division,
            authors,
        } => run_import(
            format,
            src,
            dest,
            LioImportOptions {
                provider,
                skip_ai_import,
                year,
                stage,
                divisions: division,
                authors,
            },
        ),
    }
}

fn run_configure(
    provider: Option<Provider>,
    api_key: Option<String>,
    model: Option<String>,
) -> Result<()> {
    let _ = dotenvy::dotenv();
    let mut config = config::load()?;
    let provider = match provider {
        Some(provider) => provider,
        None if api_key.is_some() => assist::resolve_provider(None)?,
        None => prompt_provider(config.provider.as_deref())?,
    };
    let existing = config
        .provider_config(provider.id())
        .cloned()
        .unwrap_or_default();
    let interactive = api_key.is_none();
    let api_key = match api_key {
        Some(key) => {
            if key.trim().is_empty() {
                bail!("API key empty");
            }
            key
        }
        None => Password::new()
            .with_prompt(format!("{} API key", provider.name()))
            .allow_empty_password(false)
            .interact()
            .context("read API key")?,
    };
    let default_model = env_value(provider.model_env())
        .or_else(|| existing.model.clone())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| provider.default_model().to_string());
    let model = match model {
        Some(model) => model,
        None if interactive => Input::new()
            .with_prompt("Model")
            .default(default_model)
            .interact_text()
            .context("read model")?,
        None => default_model,
    };
    config.provider = Some(provider.id().to_string());
    config.providers.insert(
        provider.id().to_string(),
        config::ProviderConfig {
            api_key: Some(api_key),
            model: Some(model.trim().to_string()),
        },
    );
    let path = config::save(&config)?;
    println!(
        "ok: stored {} settings in {}",
        provider.name(),
        path.display()
    );
    Ok(())
}

fn prompt_provider(current: Option<&str>) -> Result<Provider> {
    let default = current
        .and_then(|id| Provider::from_id(id).ok())
        .and_then(|provider| Provider::ALL.iter().position(|item| *item == provider))
        .unwrap_or(0);
    let selected = Select::new()
        .with_prompt("AI provider")
        .items(Provider::ALL)
        .default(default)
        .interact()
        .context("read provider")?;
    Ok(Provider::ALL[selected])
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn run_completions(shell: Shell) -> Result<()> {
    let mut command = Cli::command();
    clap_complete::generate(shell, &mut command, "taskzip", &mut std::io::stdout());
    Ok(())
}

fn run_convert(input: PathBuf) -> Result<()> {
    let output = convert::run(&input)?;
    println!("ok: converted to {}", output.display());
    Ok(())
}

fn run_check(package: PathBuf) -> Result<()> {
    let pkg = package::open(&package)?;
    let warns = check::check(&pkg)?;
    for w in warns {
        eprintln!("warn: {w}");
    }
    println!("ok: {}", pkg.id);
    Ok(())
}

fn run_tests(cmd: TestsCommand) -> Result<()> {
    match cmd {
        TestsCommand::Generate {
            package,
            write,
            force,
            out,
            timeout,
        } => run_generate(package, write, force, out, timeout),
        TestsCommand::Answers {
            package,
            input,
            out,
            write,
            solution,
            model_solution,
        } => run_answers(package, input, out, write, solution.or(model_solution)),
        TestsCommand::Validate {
            package,
            jobs,
            no_cache,
        } => run_validate(package, jobs, no_cache),
    }
}

fn run_generate(
    package: PathBuf,
    write: bool,
    force: bool,
    out: PathBuf,
    timeout: u64,
) -> Result<()> {
    let pkg = package::open(&package)?;
    check::preflight_generate(&pkg)?;
    let dst = if write { pkg.root.join("tests") } else { out };
    let report = generate::generate(&pkg, &dst, force, Duration::from_secs(timeout))?;
    println!(
        "ok: wrote inputs to {} (cached {}, regenerated {})",
        dst.display(),
        report.cached,
        report.regenerated
    );
    Ok(())
}

fn run_validate(package: PathBuf, jobs: usize, no_cache: bool) -> Result<()> {
    let pkg = package::open(&package)?;
    check::check(&pkg)?;
    exec::validate_tests(&pkg, false, exec_options(jobs, no_cache))?;
    println!("ok: validator passed");
    Ok(())
}

fn run_answers(
    package: PathBuf,
    input: PathBuf,
    out: Option<PathBuf>,
    write: bool,
    solution: Option<String>,
) -> Result<()> {
    let pkg = package::open(&package)?;
    let input = if write { pkg.root.join("tests") } else { input };
    let out = if write {
        pkg.root.join("tests")
    } else {
        out.unwrap_or_else(|| input.clone())
    };
    let report = exec::generate_answers(&pkg, &input, &out, solution.as_deref())?;
    println!(
        "ok: wrote {} answers to {} using {}",
        report.written,
        out.display(),
        report.solution
    );
    Ok(())
}

fn run_verify(
    package: PathBuf,
    solution: Option<String>,
    model_solution: Option<String>,
    jobs: usize,
    no_cache: bool,
) -> Result<()> {
    let pkg = package::open(&package)?;
    let warns = check::check(&pkg)?;
    for w in warns {
        eprintln!("warn: {w}");
    }
    let opts = exec_options(jobs, no_cache);
    exec::validate_tests(&pkg, true, opts)?;
    let rows = measure_rows(&pkg, &solution, &model_solution, opts)?;
    let mismatches: Vec<_> = rows.iter().filter_map(expected_score_mismatch).collect();
    if !mismatches.is_empty() {
        anyhow::bail!("{}", mismatches.join("\n"));
    }
    println!("ok: {} (solutions: {})", pkg.id, rows.len());
    Ok(())
}

fn run_score(
    package: PathBuf,
    write: bool,
    solution: Option<String>,
    model_solution: Option<String>,
    jobs: usize,
    no_cache: bool,
) -> Result<()> {
    let pkg = package::open(&package)?;
    check::check(&pkg)?;
    if write && pkg.archive.is_some() {
        anyhow::bail!("score --write requires an unpacked directory");
    }
    let opts = exec_options(jobs, no_cache);
    let rows = measure_rows(&pkg, &solution, &model_solution, opts)?;
    for row in &rows {
        println!(
            "{}: {:.2}/{:.0} (ran {}, cached {})",
            row.fname, row.score, row.total, row.ran, row.cached
        );
    }
    if write {
        let scores: Vec<_> = rows
            .iter()
            .map(|row| (row.fname.clone(), row.score))
            .collect();
        measure::write_scores(&pkg.root.join("task.toml"), &scores)?;
        println!("ok: wrote {} measured scores", scores.len());
    } else {
        println!("ok: measured {} solutions", rows.len());
    }
    Ok(())
}

fn exec_options(jobs: usize, no_cache: bool) -> measure::ExecOptions {
    let jobs = match jobs {
        0 => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        n => n,
    };
    measure::ExecOptions {
        jobs,
        cache: !no_cache,
    }
}

fn run_options<'a>(
    solution: &'a Option<String>,
    model: &'a Option<String>,
    exec: measure::ExecOptions,
) -> exec::RunOptions<'a> {
    exec::RunOptions {
        solution: solution.as_deref(),
        model: model.as_deref(),
        exec,
    }
}

fn measure_rows(
    pkg: &package::Package,
    solution: &Option<String>,
    model: &Option<String>,
    opts: measure::ExecOptions,
) -> Result<Vec<exec::SolutionRun>> {
    if let (None, Some(name)) = (solution, model) {
        let first = exec::run_solutions(
            pkg,
            &exec::RunOptions {
                solution: Some(name),
                model: Some(name),
                exec: opts,
            },
        )?;
        check_model_solution(&first, Some(name))?;
    }
    let rows = exec::run_solutions(pkg, &run_options(solution, model, opts))?;
    check_model_solution(&rows, model.as_deref())?;
    Ok(rows)
}

fn check_model_solution(rows: &[exec::SolutionRun], model: Option<&str>) -> Result<()> {
    let Some(name) = model else {
        return Ok(());
    };
    let row = rows
        .iter()
        .find(|row| row.fname == name)
        .ok_or_else(|| anyhow::anyhow!("model solution not found: {name}"))?;
    if row.score + 0.001 < row.total {
        anyhow::bail!(
            "{}: model solution scored {:.2}/{:.0}",
            row.fname,
            row.score,
            row.total
        );
    }
    Ok(())
}

fn expected_score_mismatch(r: &exec::SolutionRun) -> Option<String> {
    let exp = r.expected?;
    if (exp - r.score).abs() <= 0.05 {
        return None;
    }
    Some(format!(
        "{}: score {:.2}/{:.0} != expected {:.2}",
        r.fname, r.score, r.total, exp
    ))
}

fn run_import(
    format: ExternalFormat,
    src: PathBuf,
    dest: PathBuf,
    options: LioImportOptions,
) -> Result<()> {
    let provider = if options.skip_ai_import {
        Provider::default()
    } else {
        assist::resolve_provider(options.provider)?
    };
    check_import(&dest, provider, options.skip_ai_import)?;
    let origin = lio_origin(
        options.year,
        options.stage,
        options.divisions,
        options.authors,
    )?;
    let dest = match format {
        ExternalFormat::Lio2024 => import::lio2024(
            &src,
            &dest,
            origin,
            provider,
            options.skip_ai_import,
            progress::print,
        )?,
    };
    println!("ok: imported {} to {}", format, dest.display());
    Ok(())
}

fn check_import(dest: &Path, provider: Provider, skip_ai_import: bool) -> Result<()> {
    if !dest.is_dir() {
        bail!("dest is not a directory: {}", dest.display());
    }
    if !skip_ai_import {
        assist::check_api_key(provider)?;
    }
    Ok(())
}

fn lio_origin(
    year: Option<i32>,
    stage: Option<LioStage>,
    divisions: Vec<LioDivision>,
    authors: Option<String>,
) -> Result<import::LioOrigin> {
    let year = match year {
        Some(year) => year,
        None => prompt_year()?,
    };
    let stage = match stage {
        Some(stage) => stage,
        None => prompt_stage()?,
    };
    let divisions = if divisions.is_empty() {
        prompt_divisions()?
    } else {
        canonical_divisions(&divisions)
    };
    let authors = match authors {
        Some(authors) => authors,
        None => Input::new()
            .with_prompt("Authors (comma-separated, optional)")
            .allow_empty(true)
            .interact_text()
            .context("read authors")?,
    };
    Ok(import::LioOrigin {
        year,
        stage: stage.to_string(),
        divisions,
        authors: parse_authors(&authors),
    })
}

fn prompt_year() -> Result<i32> {
    let current = current_year();
    let input: String = Input::new()
        .with_prompt("Year (YYYY or YYYY/YYYY)")
        .default(current.to_string())
        .validate_with(|value: &String| parse_lio_year(value).map(|_| ()))
        .interact_text()
        .context("read year")?;
    parse_lio_year(&input).map_err(anyhow::Error::msg)
}

fn prompt_stage() -> Result<LioStage> {
    let stages = [
        LioStage::School,
        LioStage::Municipal,
        LioStage::National,
        LioStage::Selection,
    ];
    let selected = Select::new()
        .with_prompt("Stage")
        .items(stages)
        .default(0)
        .interact()
        .context("read stage")?;
    Ok(stages[selected])
}

fn prompt_divisions() -> Result<Vec<String>> {
    let choices = ["junior", "senior", "both"];
    let selected = Select::new()
        .with_prompt("Age group")
        .items(choices)
        .default(0)
        .interact()
        .context("read age group")?;
    Ok(match selected {
        0 => vec!["junior".into()],
        1 => vec!["senior".into()],
        _ => vec!["junior".into(), "senior".into()],
    })
}

fn canonical_divisions(selected: &[LioDivision]) -> Vec<String> {
    [LioDivision::Junior, LioDivision::Senior]
        .into_iter()
        .filter(|division| selected.contains(division))
        .map(|division| division.to_string())
        .collect()
}

fn parse_lio_year(value: &str) -> Result<i32, String> {
    let parts: Vec<_> = value.trim().split('/').collect();
    let year = match parts.as_slice() {
        [year] => parse_year_number(year)?,
        [first, second] => {
            let first = parse_year_number(first)?;
            let second = parse_year_number(second)?;
            if second != first + 1 {
                return Err("academic years must be consecutive".into());
            }
            second
        }
        _ => return Err("use YYYY or YYYY/YYYY".into()),
    };
    if !(1986..=current_year() + 1).contains(&year) {
        return Err(format!("year must be 1986-{}", current_year() + 1));
    }
    Ok(year)
}

fn parse_year_number(value: &str) -> Result<i32, String> {
    if value.len() != 4 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err("use a four-digit year".into());
    }
    value.parse().map_err(|_| "invalid year".into())
}

fn current_year() -> i32 {
    Local::now().year()
}

fn parse_authors(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|author| !author.is_empty())
        .map(str::to_string)
        .collect()
}
