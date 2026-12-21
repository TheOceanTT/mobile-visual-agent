use super::{Case, Visual};
use anyhow::{Context, Result, bail, ensure};
use calamine::{Reader, Xlsx, open_workbook};
use std::{collections::HashSet, fs, path::Path};

fn table(path: &Path) -> Result<Vec<Vec<String>>> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "xlsx" => {
            let mut book: Xlsx<_> = open_workbook(path).context("invalid_xlsx")?;
            let sheet = book
                .worksheet_range_at(0)
                .context("missing_sheet")?
                .context("invalid_xlsx")?;
            Ok(sheet
                .rows()
                .map(|row| row.iter().map(ToString::to_string).collect())
                .collect())
        }
        "csv" => {
            let mut reader = csv::ReaderBuilder::new()
                .has_headers(false)
                .from_path(path)
                .context("file_read_failed")?;
            reader
                .records()
                .map(|line| {
                    Ok(line
                        .context("invalid_csv")?
                        .iter()
                        .map(String::from)
                        .collect())
                })
                .collect()
        }
        "md" => {
            let data = fs::read_to_string(path).context("file_read_failed")?;
            let mut rows = Vec::new();
            for line in data.trim_start_matches('\u{feff}').lines().map(str::trim) {
                if !line.starts_with('|') {
                    continue;
                }
                let inner = line
                    .strip_prefix('|')
                    .unwrap()
                    .strip_suffix('|')
                    .context("invalid_markdown_table")?;
                let mut cells = vec![String::new()];
                let mut chars = inner.chars().peekable();
                while let Some(c) = chars.next() {
                    match c {
                        '|' => cells.push(String::new()),
                        '\\' if chars.peek() == Some(&'|') => {
                            cells.last_mut().unwrap().push(chars.next().unwrap())
                        }
                        _ => cells.last_mut().unwrap().push(c),
                    }
                }
                rows.push(cells);
            }
            ensure!(
                rows.len() >= 2
                    && rows[1].len() == rows[0].len()
                    && rows[1].iter().all(|v| {
                        let s = v.trim().trim_matches(':');
                        !s.is_empty() && s.chars().all(|c| c == '-')
                    }),
                "invalid_markdown_table"
            );
            rows.remove(1);
            Ok(rows)
        }
        _ => bail!("unsupported_suite_format"),
    }
}

pub fn read(path: &Path, local: bool) -> Result<Vec<Case>> {
    let mut rows = table(path)?.into_iter();
    let header = rows.next().context("empty_suite")?;
    let columns: Vec<_> = header
        .iter()
        .map(|name| match name.trim() {
            "用例编号" | "id" => Ok("id"),
            "测试目标" | "task" => Ok("task"),
            "预期结果" | "expect" => Ok("expect"),
            "视觉检查" | "visual" => Ok("visual"),
            "恢复步骤" | "reset" => Ok("reset"),
            _ => bail!("unknown_suite_column"),
        })
        .collect::<Result<_>>()?;
    ensure!(
        columns.iter().collect::<HashSet<_>>().len() == columns.len()
            && ["id", "task", "expect"].iter().all(|k| columns.contains(k)),
        "invalid_suite_header"
    );
    let mut ids = HashSet::new();
    let mut cases = vec![];
    for (index, row) in rows.enumerate() {
        if row.iter().all(|s| s.trim().is_empty()) {
            continue;
        }
        let n = index + 1;
        ensure!(row.len() == columns.len(), "invalid_columns_case_{n}");
        let get = |name| {
            columns
                .iter()
                .position(|k| *k == name)
                .map_or("", |i| row[i].trim())
        };
        let (id, task, expect, reset) = (get("id"), get("task"), get("expect"), get("reset"));
        ensure!(
            !id.is_empty() && !task.is_empty() && !expect.is_empty(),
            "missing_field_case_{n}"
        );
        ensure!(ids.insert(id.to_owned()), "duplicate_id_case_{n}");
        let visual = match get("visual") {
            "" | "无" | "none" => None,
            "无闪烁" | "无回退" | "无选中态回退" | "reversion" => {
                Some(Visual::Reversion)
            }
            "无白屏" | "white" => Some(Visual::White),
            "无异常弹窗" | "no-alert" => Some(Visual::NoAlert),
            _ => bail!("unknown_visual_case_{n}"),
        };
        let target = expect
            .strip_prefix("显示")
            .or_else(|| expect.strip_prefix("可见"))
            .unwrap_or(expect);
        let selected = target
            .strip_suffix("处于选中状态")
            .or_else(|| target.strip_prefix("选中:"));
        let expected = selected.unwrap_or(target).trim();
        ensure!(!expected.is_empty(), "missing_expect_case_{n}");
        if local {
            crate::task::validate_commands(task)
                .with_context(|| format!("invalid_task_case_{n}"))?;
        }
        if !reset.is_empty() {
            crate::task::validate_commands(reset)
                .with_context(|| format!("invalid_reset_case_{n}"))?;
        }
        cases.push(Case {
            id: id.into(),
            task: task.into(),
            expected: expected.into(),
            selected: selected.is_some(),
            visual,
            reset: reset.into(),
        });
    }
    ensure!(!cases.is_empty(), "empty_suite");
    Ok(cases)
}
