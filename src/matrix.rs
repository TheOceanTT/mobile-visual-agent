use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::HashSet, env};
use tokio::process::Command;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    device: String,
    mode: String,
    case: Option<String>,
    video: Option<bool>,
    server_env: Option<String>,
    token_env: Option<String>,
}
pub async fn run(input: serde_json::Value) -> Result<u8> {
    let rows: Vec<Row> = serde_json::from_value(input).context("invalid_matrix")?;
    ensure!(!rows.is_empty(), "empty_matrix");
    let mut devices = HashSet::new();
    let mut commands = vec![];
    let valid = regex::Regex::new("^[A-Z][A-Z0-9_]+$")?;
    for row in rows {
        ensure!(
            !row.device.is_empty() && devices.insert(row.device.clone()),
            "missing_or_duplicate_device"
        );
        ensure!(
            matches!(row.mode.as_str(), "hybrid" | "probe"),
            "invalid_mode"
        );
        let mut cmd = Command::new(env::current_exe()?);
        cmd.kill_on_drop(true)
            .args(["run", "--device", &row.device, "--mode", &row.mode]);
        if let Some(name) = row.server_env {
            ensure!(valid.is_match(&name), "invalid_env_name");
            let url = reqwest::Url::parse(&env::var(name).context("invalid_worker_url")?)
                .context("invalid_worker_url")?;
            ensure!(
                url.scheme() == "https" && url.username().is_empty() && url.password().is_none(),
                "invalid_worker_url"
            );
            let token = if let Some(name) = row.token_env {
                ensure!(valid.is_match(&name), "invalid_env_name");
                env::var(name)
                    .ok()
                    .filter(|s| !s.is_empty())
                    .context("missing_worker_token")?
            } else {
                String::new()
            };
            cmd.env("ARGENT_TOOLS_URL", url.as_str())
                .env("ARGENT_AUTH_TOKEN", token);
        } else {
            ensure!(row.token_env.is_none(), "missing_worker_token")
        }
        if row.video == Some(true) {
            cmd.arg("--video");
        }
        if row.mode == "hybrid" {
            cmd.arg("--case").arg(row.case.context("missing_case")?);
        }
        commands.push(cmd);
    }
    let jobs = commands
        .iter_mut()
        .map(Command::spawn)
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut codes = vec![];
    for mut job in jobs {
        codes.push(job.wait().await?.code().unwrap_or(3) as u8);
    }
    Ok(codes
        .into_iter()
        .max_by_key(|c| match c {
            1 => 2,
            2 => 1,
            _ => *c,
        })
        .unwrap())
}
