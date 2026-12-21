use super::temporal::Point;
use std::{collections::VecDeque, io::BufRead, time::Instant};
use tokio::sync::mpsc::{self, Receiver};

// 只保留最近五秒的稀疏画面，并优先保留突变前后的帧。逐帧指标仍由主循环记录。
pub struct History {
    frames: VecDeque<Point>,
    input: Receiver<String>,
}

pub struct Replay {
    pub question: String,
    pub points: Vec<Point>,
}

impl History {
    pub fn start(first: &Point, control: Option<&crate::companion::Control>, stdin: bool) -> Self {
        let (tx, input) = mpsc::channel(1);
        if let Some(c) = control {
            c.enable_replay(tx.clone());
        }
        if stdin {
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    if !line.trim().is_empty() && tx.blocking_send(line).is_err() {
                        break;
                    }
                }
            });
            eprintln!("观察期间可直接输入追问，如「刚才好像跳了一下，帮我回看一下」。");
        }
        Self {
            frames: VecDeque::from([first.clone()]),
            input,
        }
    }

    pub fn record(&mut self, before: &Point, now: &Point) {
        let s = &now.sample;
        while self
            .frames
            .front()
            .is_some_and(|p| s.ms - p.sample.ms > 5000)
        {
            self.frames.pop_front();
        }
        let event = s.reversed
            || s.reverted
            || s.resumed_after_ms.is_some()
            || s.dy.is_some_and(|v| v.abs() >= 40);
        if event
            && self
                .frames
                .back()
                .is_none_or(|p| p.sample.seq != before.sample.seq)
        {
            self.frames.push_back(before.clone());
        }
        if event || self.frames.back().is_none_or(|p| s.ms - p.sample.ms >= 500) {
            self.frames.push_back(now.clone());
        }
        while self.frames.len() > 12 {
            self.frames.pop_front();
        }
    }

    pub async fn next(&mut self, last: &Point, origin: Instant) -> Option<Replay> {
        let question = self.input.recv().await?;
        Some(self.question(question, last, origin))
    }
    pub fn close(&mut self, last: &Point, origin: Instant) -> Option<Replay> {
        // 通道容量为一。关闭后只可能余下一条已确认的请求。
        self.input.close();
        let question = self.input.try_recv().ok()?;
        Some(self.question(question, last, origin))
    }
    fn question(&self, question: String, last: &Point, origin: Instant) -> Replay {
        let now_ms = origin.elapsed().as_millis() as u64;
        // 按提问时刻裁剪历史，按变化出帧的设备静止时没有新帧触发清理。
        let mut points: Vec<_> = self
            .frames
            .iter()
            .filter(|p| now_ms.saturating_sub(p.sample.ms) <= 5000)
            .cloned()
            .collect();
        if points
            .last()
            .is_none_or(|p| p.sample.seq != last.sample.seq)
        {
            points.push(last.clone());
        }
        // 保留首尾，优先保留反转、暂停和闪回附近的连续帧。
        while points.len() > 6 {
            let i = (1..points.len() - 1)
                .min_by_key(|&i| {
                    let p = &points[i].sample;
                    (
                        p.reverted
                            || p.reversed
                            || p.resumed_after_ms.is_some()
                            || points[i + 1].sample.reverted,
                        p.changed_ppm,
                    )
                })
                .unwrap();
            points.remove(i);
        }
        Replay { question, points }
    }
}
