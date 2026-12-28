use super::Gesture;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn forbidden(text: &str) -> bool {
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)输入|下单|授权|充值|打赏|关注|点赞|加入购物车|登录|\b(type|buy|login|follow|donate|like|order)\b|add to cart|sign in"
        ).unwrap()
    });
    crate::task::RISK.is_match(text)
        || crate::driver::SENSITIVE.is_match(text)
        || EXTRA.is_match(text)
}

// 只把原文中明确的导航动作列入授权。模型不得跳过已要求的动作或自行加一步。
pub(super) fn actions(task: &str) -> Result<Vec<&'static str>> {
    let verbs = [
        (Regex::new("(?i)长按|long[ -]?press")?, "longPress"),
        (Regex::new("(?i)滑|滚动|swipe|scroll")?, "swipe"),
        (
            Regex::new(
                "(?i)点击|点按|打开|进入|收起|关闭|返回|切换|查看|展开|tap|open|close|back",
            )?,
            "tap",
        ),
    ];
    let negative = Regex::new("不要|禁止|别点|不许|无需|不要再|不能|(?i:do not|don't)")?;
    let directions = [
        (Regex::new("(?i)上滑|向上|往上|upward|\\bup\\b")?, "swipeUp"),
        (
            Regex::new("(?i)下滑|向下|往下|downward|\\bdown\\b")?,
            "swipeDown",
        ),
        (Regex::new("(?i)左滑|向左|往左|\\bleft\\b")?, "swipeLeft"),
        (Regex::new("(?i)右滑|向右|往右|\\bright\\b")?, "swipeRight"),
    ];
    let mut actions = vec![];
    for clause in task.split(['，', ',', '。', ';', '；', '\n']) {
        if negative.is_match(clause) {
            continue;
        }
        if let Some((_, kind)) = verbs.iter().find(|(r, _)| r.is_match(clause)) {
            if *kind == "swipe" {
                let mut matched = directions.iter().filter(|(r, _)| r.is_match(clause));
                let direction = matched.next().context("unsupported_visual_goal")?;
                ensure!(matched.next().is_none(), "unsupported_visual_goal");
                actions.push(direction.1);
            } else {
                actions.push(*kind);
            }
        }
    }
    ensure!((1..=16).contains(&actions.len()), "unsupported_visual_goal");
    Ok(actions)
}

pub(super) fn permits(expected: Option<&&str>, gesture: Gesture) -> bool {
    let name = match gesture {
        Gesture::SwipeUp | Gesture::ScrollUp => "swipeUp",
        Gesture::SwipeDown | Gesture::ScrollDown => "swipeDown",
        Gesture::SwipeLeft => "swipeLeft",
        Gesture::SwipeRight => "swipeRight",
        _ => gesture.operation().name(),
    };
    expected.is_some_and(|a| *a == name)
}
