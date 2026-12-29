mod action;
mod ask;
mod companion;
mod device;
mod driver;
mod gemini;
mod library;
mod live;
mod matrix;
mod native;
mod observe;
mod planner;
mod report;
mod runner;
mod scenario;
mod selector;
mod suite;
mod task;
mod vision;
mod visual;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use report::reason;
use runner::{root, run};
use scenario::Scenario;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

#[derive(Parser)]
#[command(about = "Mobile UI automation and visual checks")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Describe a phone task or a continuous visual check in one sentence
    Ask(ask::Args),
    /// Use Gemini Live for a natural-language task (GEMINI_API_KEY)
    Live(ask::Args),
    /// Run an Excel, CSV or Markdown test suite on one device
    Test(suite::Args),
    /// Watch a live stream with a multimodal model, without controlling the device
    Observe(observe::Args),
    Validate {
        #[arg(long)]
        case: PathBuf,
    },
    Run(Options),
    Submit(Options),
    Status {
        id: Uuid,
    },
    Stop {
        id: Uuid,
    },
    Matrix {
        file: PathBuf,
    },
    #[command(hide = true)]
    Library,
    #[command(hide = true)]
    CheckInput,
}
#[derive(Args, Default)]
struct Options {
    /// Native drivers imply live vision-only mode
    #[arg(long, value_enum, default_value = "argent")]
    driver: native::DriverKind,
    #[arg(skip)]
    provider: vision::Provider,
    /// Use pixels only, without UI trees or accessibility descriptions
    #[arg(long)]
    vision_only: bool,
    #[arg(long)]
    visual_case: Option<PathBuf>,
    #[arg(long)]
    allow_actions: bool,
    #[arg(skip)]
    save_visual_case: bool,
    #[arg(skip)]
    natural: bool,
    #[arg(skip)]
    json_output: bool,
    #[arg(skip)]
    allow_navigation: bool,
    #[arg(skip)]
    suite: Option<suite::Suite>,
    #[arg(skip)]
    observation: Option<observe::Settings>,
    #[arg(skip)]
    platform: Option<device::Platform>,
    #[arg(long)]
    device: Option<String>,
    #[arg(long)]
    panel: Option<PathBuf>,
    #[arg(long, conflicts_with_all = ["panel", "stream_url"], help = "Discover the selected device's live stream through local Argent")]
    live: bool,
    /// Show a private local live viewer and wait for Start
    #[arg(long)]
    companion: bool,

    #[arg(
        long,
        help = "Local video source: HTTP multipart MJPEG or TCP Annex B H.264"
    )]
    stream_url: Option<String>,
    #[arg(long)]
    case: Option<PathBuf>,
    #[arg(long)]
    app: Option<String>,
    #[arg(long)]
    labels: bool,
    #[arg(long,default_value="hybrid",value_parser=["hybrid","agent","probe","inspect","replay"])]
    mode: String,
    #[arg(long)]
    task: Option<String>,
    #[arg(long,value_parser=["local","host","model"])]
    planner: Option<String>,
    #[arg(long)]
    expect: Option<String>,
    #[arg(long)]
    open: bool,
    #[arg(long)]
    allow_ui: bool,
    #[arg(long)]
    allow_screen: bool,
    #[arg(long)]
    video: bool,
    #[arg(long)]
    evidence: bool,
    #[arg(long)]
    file: Option<String>,
    #[arg(long)]
    allow_crops: bool,
}
fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(path).context("file_read_failed")?).context("invalid_json")
}
async fn entry() -> Result<u8> {
    let mut args = env::args_os().collect::<Vec<_>>();
    if args.len() == 1
        || (args.len() == 2
            && args[1].to_str().is_some_and(|s| {
                !s.starts_with('-') && (!s.is_ascii() || s.contains(char::is_whitespace))
            }))
    {
        args.insert(1, "ask".into());
    }
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) if !e.use_stderr() => {
            e.print()?;
            return Ok(0);
        }
        Err(_) => bail!("invalid_command"),
    };
    let gemini = matches!(cli.command, Action::Live(_));
    match cli.command {
        Action::Ask(args) | Action::Live(args) => {
            let structured = args.json || ask::enabled("MVA_JSON");
            return match ask::start(args, gemini).await {
                Ok(code) => Ok(code),
                Err(e) => {
                    let reason = reason(&e);
                    let answer = ask::explain(&reason);
                    if structured {
                        println!(
                            "{}",
                            json!({"status":"error","reason":reason,"answer":answer})
                        );
                    } else {
                        eprintln!("{answer} ({reason})");
                    }
                    Ok(3)
                }
            };
        }
        Action::Observe(args) => return observe::start(args).await,
        Action::Test(args) => return suite::start(args).await,
        Action::Validate { case } => {
            let s = Scenario::parse(read_json(&case)?)?;
            println!("{}", json!({"valid":true,"steps":s.steps.len()}));
        }
        Action::Run(opts) => return run(opts, false).await,
        Action::Submit(opts) => return run(opts, true).await,
        Action::Stop { id } | Action::Status { id } => {
            let dir = root().join(id.to_string());
            let report = read_json(&dir.join("report.json"))?;
            if matches!(cli.command, Action::Stop { .. }) && report["finished"].is_null() {
                fs::write(dir.join("stop"), "")?;
                println!("{}", json!({"id":id.to_string(),"stopRequested":true}));
            } else {
                println!("{report}");
            }
        }
        Action::Matrix { file } => {
            let result = matrix::run(read_json(&file)?).await;
            if let Err(e) = &result {
                eprintln!("{}", reason(e));
            }
            return result;
        }
        Action::Library => return library::run().await,
        Action::CheckInput => {
            Scenario::parse(serde_json::from_reader(std::io::stdin())?)?;
        }
    }
    Ok(0)
}
#[tokio::main(flavor = "multi_thread", worker_threads = 3)]
async fn main() -> ExitCode {
    match entry().await {
        Ok(code) => code.into(),
        Err(e) => {
            println!("{}", json!({"status":"error","reason":reason(&e)}));
            3.into()
        }
    }
}
