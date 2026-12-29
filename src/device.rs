use crate::{Options, driver::Driver, runner::root, visual};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    env,
    io::{self, BufRead, IsTerminal, Write},
    time::Duration,
};
use tokio::time::timeout;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    Ios,
    Iphone,
    IosSimulator,
    Android,
    Physical,
}

#[derive(Deserialize)]
struct Candidate {
    id: String,
    label: String,
}

pub async fn resolve(opts: &Options, background: bool) -> Result<String> {
    if opts.driver != crate::native::DriverKind::Argent {
        return opts.driver.resolve(opts.device.as_deref()).await;
    }
    if let Some(id) = opts.device.clone().or_else(|| env::var("DEVICE").ok()) {
        ensure!(!id.trim().is_empty(), "device_required");
        return Ok(id);
    }
    // 后台任务和已绑定的外部通道必须从调用方取得固定设备。
    ensure!(
        !background && opts.panel.is_none() && opts.stream_url.is_none() && opts.mode != "replay",
        "device_required"
    );
    let id = uuid::Uuid::new_v4().to_string();
    let mut driver = Driver::launch("", None, &root().join(&id), &id)?;
    let query = json!({
        "platform": opts.platform,
        "live": opts.live || opts.observation.is_some(),
        "automation": opts.mode != "probe" && (opts.observation.is_none() || opts.app.is_some()),
    });
    let result = timeout(Duration::from_secs(20), driver.call("candidates", query)).await;
    let close = driver.close().await;
    let value = result.context("device_discovery_timeout")??;
    close?;
    let candidates: Vec<Candidate> = serde_json::from_value(value).context("device_list_failed")?;
    let mut ready = Vec::new();
    for device in candidates {
        let hash = visual::hash(device.id.as_bytes());
        if !root().join(format!("{hash}.lock")).try_exists()? {
            ready.push(device);
        }
    }
    let interactive = !opts.json_output
        && opts.planner.as_deref() != Some("host")
        && io::stdin().is_terminal()
        && io::stderr().is_terminal();
    match ready.len() {
        0 => bail!("device_busy"),
        1 => {
            let device = ready.remove(0);
            if interactive {
                eprintln!("已选择 {}", device.label);
            }
            Ok(device.id)
        }
        _ if !interactive => bail!("ambiguous_device"),
        _ => choose(ready, io::stdin().lock(), io::stderr().lock()),
    }
}

fn choose(
    devices: Vec<Candidate>,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<String> {
    writeln!(output, "可用设备")?;
    for (index, device) in devices.iter().enumerate() {
        writeln!(output, "  {}. {}", index + 1, device.label)?;
    }
    loop {
        write!(output, "请选择设备编号（1–{}，q 取消） ", devices.len())?;
        output.flush()?;
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 || line.trim().eq_ignore_ascii_case("q") {
            bail!("device_selection_cancelled");
        }
        if let Ok(n) = line.trim().parse::<usize>()
            && (1..=devices.len()).contains(&n)
        {
            return Ok(devices[n - 1].id.clone());
        }
        writeln!(output, "编号无效，请重新输入。")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices() -> Vec<Candidate> {
        vec![
            Candidate {
                id: "sim".into(),
                label: "iOS 模拟器".into(),
            },
            Candidate {
                id: "usb".into(),
                label: "iPhone 真机".into(),
            },
        ]
    }

    #[test]
    fn select_number_after_invalid_input() {
        let mut output = Vec::new();
        let id = choose(choices(), &b"0\n3\n2\n"[..], &mut output).unwrap();
        assert_eq!(id, "usb");
        let menu = String::from_utf8(output).unwrap();
        assert!(menu.contains("1. iOS 模拟器"));
        assert!(menu.contains("2. iPhone 真机"));
        assert_eq!(menu.matches("编号无效").count(), 2);
    }

    #[test]
    fn cancel_selection_on_quit_or_eof() {
        for input in ["q\n", ""] {
            let error = choose(choices(), input.as_bytes(), io::sink()).unwrap_err();
            assert_eq!(error.to_string(), "device_selection_cancelled");
        }
    }
}
