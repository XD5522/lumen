//! 定时引擎：不依赖系统时间，全部为纯函数，方便测试与推理。
//!
//! 语义：
//! - 每条规则在所选星期几的 `at` 时刻触发一次。
//! - 任意时刻的自动状态由「最近一次已经发生的触发」决定；没有任何触发时为点亮。
//! - 因此通宵场景不需要特殊处理：23:30 熄灭，次日 07:00 点亮。
//! - 睡眠/关机期间错过的触发，在下次 tick 时会以最近一次触发为准补齐。

use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Serialize};
use crate::config::wildcard_match;

/// 星期几（序列化为小写英文缩写，例如 "mon"）。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    pub const ALL: [Day; 7] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun];
    pub const WEEKDAYS: [Day; 5] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri];
    pub const WEEKEND: [Day; 2] = [Day::Sat, Day::Sun];

    pub fn chrono(self) -> Weekday {
        match self {
            Day::Mon => Weekday::Mon,
            Day::Tue => Weekday::Tue,
            Day::Wed => Weekday::Wed,
            Day::Thu => Weekday::Thu,
            Day::Fri => Weekday::Fri,
            Day::Sat => Weekday::Sat,
            Day::Sun => Weekday::Sun,
        }
    }

    pub fn from_chrono(day: Weekday) -> Self {
        match day {
            Weekday::Mon => Day::Mon,
            Weekday::Tue => Day::Tue,
            Weekday::Wed => Day::Wed,
            Weekday::Thu => Day::Thu,
            Weekday::Fri => Day::Fri,
            Weekday::Sat => Day::Sat,
            Weekday::Sun => Day::Sun,
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Day::Mon => "mon",
            Day::Tue => "tue",
            Day::Wed => "wed",
            Day::Thu => "thu",
            Day::Fri => "fri",
            Day::Sat => "sat",
            Day::Sun => "sun",
        }
    }

    pub fn label_cn(self) -> &'static str {
        match self {
            Day::Mon => "周一",
            Day::Tue => "周二",
            Day::Wed => "周三",
            Day::Thu => "周四",
            Day::Fri => "周五",
            Day::Sat => "周六",
            Day::Sun => "周日",
        }
    }

    pub fn parse(value: &str) -> Option<Day> {
        match value.trim().to_ascii_lowercase().as_str() {
            "mon" | "monday" | "周一" => Some(Day::Mon),
            "tue" | "tues" | "tuesday" | "周二" => Some(Day::Tue),
            "wed" | "wednesday" | "周三" => Some(Day::Wed),
            "thu" | "thur" | "thurs" | "thursday" | "周四" => Some(Day::Thu),
            "fri" | "friday" | "周五" => Some(Day::Fri),
            "sat" | "saturday" | "周六" => Some(Day::Sat),
            "sun" | "sunday" | "周日" | "周天" => Some(Day::Sun),
            _ => None,
        }
    }
}

/// 定时动作：点亮或熄灭。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    On,
    Off,
}

impl Action {
    pub fn as_bool(self) -> bool {
        matches!(self, Action::On)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Action::On => "on",
            Action::Off => "off",
        }
    }

    pub fn label_cn(self) -> &'static str {
        match self {
            Action::On => "点亮",
            Action::Off => "熄灭",
        }
    }
}

pub fn default_true() -> bool {
    true
}

/// 一条循环定时规则。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Schedule {
    pub name: String,
    pub action: Action,
    /// 本地时间 HH:MM（24 小时制）。
    pub at: String,
    /// 在星期几触发。
    pub days: Vec<Day>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 生效设备（设备名或「厂商 名称」，支持 * / ? 通配符）。空数组表示全部受接管设备。
    #[serde(default)]
    pub targets: Vec<String>,
}

/// 默认规则：每天 23:30 熄灭，次日 07:00 点亮。
pub fn default_schedules() -> Vec<Schedule> {
    vec![
        Schedule {
            name: "夜间熄灯".to_string(),
            action: Action::Off,
            at: "23:30".to_string(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: Vec::new(),
        },
        Schedule {
            name: "清晨亮灯".to_string(),
            action: Action::On,
            at: "07:00".to_string(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: Vec::new(),
        },
    ]
}

/// 解析 HH:MM（允许 7:00 这种写法）。
pub fn parse_hhmm(value: &str) -> Option<NaiveTime> {
    let s = value.trim();
    let (h, m) = s.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.is_empty() || m.len() > 2 {
        return None;
    }
    if !h.chars().all(|c| c.is_ascii_digit()) || !m.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = h.parse().ok()?;
    let minute: u32 = m.parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    NaiveTime::from_hms_opt(hour, minute, 0)
}

/// 规范化为两位小时和分钟的 HH:MM。
pub fn normalize_hhmm(value: &str) -> Result<String, String> {
    let time = parse_hhmm(value).ok_or_else(|| format!("时间「{value}」无效，请使用 24 小时制 HH:MM，例如 23:30"))?;
    Ok(format!("{:02}:{:02}", time.hour(), time.minute()))
}

/// 校验并规范化一条规则（用于配置校验、CLI 和 HTTP API）。
pub fn build_schedule(
    name: &str,
    action: Action,
    at: &str,
    days: &[Day],
    enabled: bool,
    targets: &[String],
) -> Result<Schedule, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("定时名称不能为空".to_string());
    }
    if name.chars().count() > 40 {
        return Err("定时名称不能超过 40 个字符".to_string());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("定时名称不能包含控制字符".to_string());
    }
    let at = normalize_hhmm(at)?;
    if days.is_empty() {
        return Err("至少需要选择一天".to_string());
    }
    let mut normalized_days: Vec<Day> = Vec::with_capacity(days.len());
    for day in days {
        if normalized_days.contains(day) {
            return Err("星期列表中存在重复项".to_string());
        }
        normalized_days.push(*day);
    }
    // 统一按周一..周日排序，避免仅顺序不同导致配置抖动。
    normalized_days.sort();
    if targets.len() > 64 {
        return Err("一条定时规则最多指定 64 台设备".to_string());
    }
    let mut normalized_targets: Vec<String> = Vec::new();
    for target in targets {
        let t = target.trim();
        if t.is_empty() {
            return Err("适用设备名称不能为空".to_string());
        }
        if t.chars().count() > 160 {
            return Err(format!("适用设备名称过长：{t}"));
        }
        if t.chars().any(|c| c.is_control()) {
            return Err("适用设备名称不能包含控制字符".to_string());
        }
        if normalized_targets.iter().any(|existing| existing.eq_ignore_ascii_case(t)) {
            return Err(format!("适用设备列表中存在重复项：{t}"));
        }
        normalized_targets.push(t.to_string());
    }
    normalized_targets.sort_by_key(|s| s.to_lowercase());
    Ok(Schedule { name: name.to_string(), action, at, days: normalized_days, enabled, targets: normalized_targets })
}

/// 解析 CLI 的 --days 参数：all / weekdays / weekend，或 mon,tue,...
pub fn parse_days(spec: &str) -> Result<Vec<Day>, String> {
    let s = spec.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err("星期不能为空".to_string());
    }
    match s.as_str() {
        "all" | "everyday" | "daily" => return Ok(Day::ALL.to_vec()),
        "weekdays" | "workdays" => return Ok(Day::WEEKDAYS.to_vec()),
        "weekend" | "weekends" => return Ok(Day::WEEKEND.to_vec()),
        _ => {}
    }
    let mut days = Vec::new();
    for part in s.split(',') {
        let day = Day::parse(part).ok_or_else(|| format!("无法识别星期「{}」。可用：mon,tue,wed,thu,fri,sat,sun，或 all / weekdays / weekend", part.trim()))?;
        if days.contains(&day) {
            return Err(format!("星期「{}」重复，请去掉重复项", part.trim()));
        }
        days.push(day);
    }
    if days.is_empty() {
        return Err("至少需要指定一天".to_string());
    }
    days.sort();
    Ok(days)
}

/// 星期的中文描述（每天 / 工作日 / 周末 / 周一、周三…）。
pub fn days_label(days: &[Day]) -> String {
    let mut sorted = days.to_vec();
    sorted.sort();
    sorted.dedup();
    if sorted.len() == 7 {
        return "每天".to_string();
    }
    if sorted == Day::WEEKDAYS {
        return "工作日".to_string();
    }
    if sorted == Day::WEEKEND {
        return "周末".to_string();
    }
    sorted.iter().map(|d| d.label_cn()).collect::<Vec<_>>().join("、")
}

/// 一次具体的定时触发。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledMoment {
    /// 在 schedules 数组中的下标。
    pub index: usize,
    /// 稳定的事件标识，用于判断是否有新的定时点到达。
    pub key: String,
    /// 本地触发时刻（不含时区）。
    pub at: NaiveDateTime,
    pub name: String,
    pub action: Action,
    /// 触发时生效的设备列表（空 = 全部）。
    pub targets: Vec<String>,
}

/// 当前时刻的定时求值结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleOutcome {
    /// 不大于当前时刻的最近一次触发。
    pub latest: Option<ScheduledMoment>,
    /// 严格大于当前时刻的下一次触发。
    pub next: Option<ScheduledMoment>,
}

impl ScheduleOutcome {
    /// 当前自动模式应处的开关状态；没有任何定时点时为点亮。
    pub fn auto_on(&self) -> bool {
        self.latest.as_ref().map(|m| m.action.as_bool()).unwrap_or(true)
    }
}

fn moment(index: usize, schedule: &Schedule, at: NaiveDateTime) -> ScheduledMoment {
    let key = format!(
        "{}:{}:{}",
        index,
        at.format("%Y-%m-%dT%H:%M"),
        schedule.action.as_str()
    );
    ScheduledMoment { index, key, at, name: schedule.name.clone(), action: schedule.action, targets: schedule.targets.clone() }
}

fn latest_rank(m: &ScheduledMoment) -> (NaiveDateTime, bool, usize) {
    // 同一分钟冲突时：熄灭优先，其次取数组下标更大的（更靠后的规则）。
    (m.at, m.action == Action::Off, m.index)
}

/// 计算当前时刻之前最近一次触发和之后最近一次触发。
///
/// 搜索窗口为前后 8 天，足以覆盖任意按星期循环的规则。
pub fn evaluate(schedules: &[Schedule], now: NaiveDateTime) -> ScheduleOutcome {
    evaluate_filtered(schedules, now, |_| true)
}

/// 规则是否适用于指定设备。空 targets = 全部设备；否则对设备名或「厂商 名称」做通配符匹配。
pub fn schedule_applies_to(schedule: &Schedule, vendor: &str, device_name: &str) -> bool {
    if schedule.targets.is_empty() {
        return true;
    }
    let full = format!("{vendor} {device_name}");
    schedule
        .targets
        .iter()
        .any(|target| wildcard_match(target, device_name) || wildcard_match(target, &full))
}

/// 只考虑适用于该设备的规则，求该设备当前应点亮还是熄灭（没有适用规则时默认点亮）。
pub fn evaluate_for_device(schedules: &[Schedule], vendor: &str, device_name: &str, now: NaiveDateTime) -> ScheduleOutcome {
    evaluate_filtered(schedules, now, |s| schedule_applies_to(s, vendor, device_name))
}

pub fn device_auto_on(schedules: &[Schedule], vendor: &str, device_name: &str, now: DateTime<Local>) -> bool {
    evaluate_for_device(schedules, vendor, device_name, now.naive_local()).auto_on()
}

fn evaluate_filtered<F: Fn(&Schedule) -> bool>(schedules: &[Schedule], now: NaiveDateTime, applies: F) -> ScheduleOutcome {
    let today = now.date();
    let mut latest: Option<ScheduledMoment> = None;
    let mut next: Option<ScheduledMoment> = None;

    for (index, schedule) in schedules.iter().enumerate() {
        if !schedule.enabled {
            continue;
        }
        if !applies(schedule) {
            continue;
        }
        let Some(time) = parse_hhmm(&schedule.at) else {
            // 无效规则会被配置校验拦截；这里保守跳过，绝不让守护进程崩溃。
            continue;
        };
        if schedule.days.is_empty() {
            continue;
        }

        // 最近一次已经发生的触发。
        for back in 0..8u64 {
            let Some(date) = today.checked_sub_days(Days::new(back)) else {
                continue;
            };
            if !schedule.days.contains(&Day::from_chrono(date.weekday())) {
                continue;
            }
            let dt = date.and_time(time);
            if dt <= now {
                let cand = moment(index, schedule, dt);
                let replace = match &latest {
                    None => true,
                    Some(current) => latest_rank(&cand) > latest_rank(current),
                };
                if replace {
                    latest = Some(cand);
                }
                break;
            }
        }

        // 下一次将要发生的触发。
        for forward in 0..8u64 {
            let Some(date) = today.checked_add_days(Days::new(forward)) else {
                continue;
            };
            if !schedule.days.contains(&Day::from_chrono(date.weekday())) {
                continue;
            }
            let dt = date.and_time(time);
            if dt > now {
                let cand = moment(index, schedule, dt);
                let replace = match &next {
                    None => true,
                    Some(current) => {
                        if cand.at != current.at {
                            cand.at < current.at
                        } else {
                            // 同一分钟冲突时结果由“熄灭优先、下标更大”的规则决定；
                            // 预告的下一条也必须按相同顺序选出，避免预告一条实际会被覆盖的 On 规则。
                            (cand.action == Action::Off, cand.index) > (current.action == Action::Off, current.index)
                        }
                    }
                };
                if replace {
                    next = Some(cand);
                }
                break;
            }
        }
    }

    ScheduleOutcome { latest, next }
}

/// 方便调用方从 Local 时间求值。
pub fn evaluate_local(schedules: &[Schedule], now: DateTime<Local>) -> ScheduleOutcome {
    evaluate(schedules, now.naive_local())
}

/// 将日期时间格式化为界面友好的 `YYYY-MM-DD HH:MM`。
pub fn format_naive(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%d %H:%M").to_string()
}

/// 解析 `YYYY-MM-DD HH:MM`（用于测试与显示辅助）。
pub fn parse_naive(value: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M").ok()
}

/// 将秒数格式化为「X 小时 Y 分钟」或「Y 分钟」。
pub fn format_duration_cn(seconds: i64) -> String {
    let secs = seconds.max(0);
    let total_minutes = (secs + 30) / 60;
    if total_minutes >= 60 {
        let h = total_minutes / 60;
        let m = total_minutes % 60;
        if m == 0 { format!("{h} 小时") } else { format!("{h} 小时 {m} 分钟") }
    } else if total_minutes >= 1 {
        format!("{total_minutes} 分钟")
    } else {
        "不到 1 分钟".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched(name: &str, action: Action, at: &str, days: &[Day]) -> Schedule {
        Schedule { name: name.into(), action, at: at.into(), days: days.to_vec(), enabled: true, targets: Vec::new() }
    }

    fn default_pair() -> Vec<Schedule> {
        vec![
            sched("夜间熄灯", Action::Off, "23:30", &Day::ALL),
            sched("清晨亮灯", Action::On, "07:00", &Day::ALL),
        ]
    }

    #[test]
    fn overnight_state_follows_latest_event() {
        let rules = default_pair();
        let cases = [
            ("2026-12-25 12:00", true, "清晨亮灯", Action::On, "2026-12-25 23:30"),
            ("2026-12-25 23:29", true, "清晨亮灯", Action::On, "2026-12-25 23:30"),
            ("2026-12-25 23:30", false, "夜间熄灯", Action::Off, "2026-12-26 07:00"),
            ("2026-12-25 23:45", false, "夜间熄灯", Action::Off, "2026-12-26 07:00"),
            ("2026-12-26 00:01", false, "夜间熄灯", Action::Off, "2026-12-26 07:00"),
            ("2026-12-26 06:59", false, "夜间熄灯", Action::Off, "2026-12-26 07:00"),
            ("2026-12-26 07:00", true, "清晨亮灯", Action::On, "2026-12-26 23:30"),
        ];
        for (now_s, want_on, want_name, want_action, want_next) in cases {
            let now = parse_naive(now_s).unwrap();
            let out = evaluate(&rules, now);
            assert_eq!(out.auto_on(), want_on, "auto_on at {now_s}");
            let latest = out.latest.expect("latest");
            assert_eq!(latest.name, want_name, "latest name at {now_s}");
            assert_eq!(latest.action, want_action, "latest action at {now_s}");
            assert_eq!(format_naive(out.next.expect("next").at), want_next, "next at {now_s}");
        }
    }

    #[test]
    fn late_evaluation_after_sleep_catches_up() {
        let rules = default_pair();
        // 电脑在 23:00 睡眠，凌晨 02:00 唤醒：应直接得到熄灭状态。
        let out = evaluate(&rules, parse_naive("2026-12-26 02:00").unwrap());
        assert!(!out.auto_on());
        assert_eq!(out.latest.unwrap().name, "夜间熄灯");
        // 到 09:00 才唤醒：应直接得到点亮状态。
        let out = evaluate(&rules, parse_naive("2026-12-26 09:00").unwrap());
        assert!(out.auto_on());
        assert_eq!(out.latest.unwrap().name, "清晨亮灯");
    }

    #[test]
    fn weekday_only_rules_keep_weekend_off_and_turn_on_monday() {
        let rules = vec![
            sched("工作日熄灯", Action::Off, "23:30", &Day::WEEKDAYS),
            sched("工作日亮灯", Action::On, "07:00", &Day::WEEKDAYS),
        ];
        // 2026-12-25 是周五，2026-12-28 是周一。
        let fri_night = evaluate(&rules, parse_naive("2026-12-25 23:45").unwrap());
        assert!(!fri_night.auto_on());
        let sat = evaluate(&rules, parse_naive("2026-12-26 12:00").unwrap());
        assert!(!sat.auto_on());
        let sun = evaluate(&rules, parse_naive("2026-12-27 12:00").unwrap());
        assert!(!sun.auto_on());
        assert_eq!(format_naive(sun.next.unwrap().at), "2026-12-28 07:00");
        let mon = evaluate(&rules, parse_naive("2026-12-28 07:00").unwrap());
        assert!(mon.auto_on());
    }

    #[test]
    fn no_rules_or_all_disabled_means_on() {
        let now = parse_naive("2026-12-25 23:45").unwrap();
        assert!(evaluate(&[], now).auto_on());
        let mut rules = default_pair();
        rules.iter_mut().for_each(|r| r.enabled = false);
        let out = evaluate(&rules, now);
        assert!(out.auto_on());
        assert!(out.latest.is_none());
        assert!(out.next.is_none());
    }

    #[test]
    fn conflicting_events_off_wins() {
        let rules = vec![
            sched("点亮", Action::On, "23:30", &Day::ALL),
            sched("熄灭", Action::Off, "23:30", &Day::ALL),
        ];
        let out = evaluate(&rules, parse_naive("2026-12-25 23:30").unwrap());
        assert!(!out.auto_on());
        assert_eq!(out.latest.unwrap().name, "熄灭");
        // 到达之前预告的下一条也应是最终胜出的「熄灭」，而不是会被覆盖的「点亮」。
        let before = evaluate(&rules, parse_naive("2026-12-25 22:00").unwrap());
        let upcoming = before.next.expect("next event");
        assert_eq!(upcoming.name, "熄灭");
        assert_eq!(upcoming.action, Action::Off);
    }

    #[test]
    fn event_key_changes_on_action_same_slot_and_not_on_name() {
        let now = parse_naive("2026-12-25 23:35").unwrap();
        let base = vec![sched("a", Action::Off, "23:30", &Day::ALL)];
        let renamed = vec![sched("b", Action::Off, "23:30", &Day::ALL)];
        let flipped = vec![sched("a", Action::On, "23:30", &Day::ALL)];
        let key = |rules: &[Schedule]| evaluate(rules, now).latest.unwrap().key;
        assert_eq!(key(&base), key(&renamed));
        assert_ne!(key(&base), key(&flipped));
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(normalize_hhmm("7:05").unwrap(), "07:05");
        assert_eq!(normalize_hhmm("23:59").unwrap(), "23:59");
        assert!(normalize_hhmm("24:00").is_err());
        assert!(normalize_hhmm("12:60").is_err());
        assert!(normalize_hhmm("noon").is_err());
        assert_eq!(parse_days("weekdays").unwrap(), Day::WEEKDAYS.to_vec());
        assert_eq!(parse_days("sat,sun").unwrap(), Day::WEEKEND.to_vec());
        assert!(parse_days("mon,mon").is_err(), "duplicate day must be rejected instead of silently deduplicated");
        assert_eq!(days_label(&Day::ALL), "每天");
        assert_eq!(days_label(&Day::WEEKEND), "周末");
        assert_eq!(days_label(&[Day::Fri, Day::Mon]), "周一、周五");
        assert!(parse_days("funday").is_err());
    }

    #[test]
    fn build_schedule_normalizes_and_validates() {
        let s = build_schedule("  晚安  ", Action::Off, "7:00", &[Day::Sun, Day::Mon, Day::Sun], true, &[]);
        assert!(s.is_err(), "duplicate days are rejected");
        let s = build_schedule("  晚安  ", Action::Off, "7:00", &[Day::Sun, Day::Mon], true, &[]).unwrap();
        assert_eq!(s.name, "晚安");
        assert_eq!(s.at, "07:00");
        assert_eq!(s.days, vec![Day::Mon, Day::Sun]);
        assert!(build_schedule("", Action::Off, "07:00", &Day::ALL, true, &[]).is_err());
        assert!(build_schedule("x", Action::Off, "07:00", &[], true, &[]).is_err());
    }

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration_cn(0), "不到 1 分钟");
        assert_eq!(format_duration_cn(59), "1 分钟");
        assert_eq!(format_duration_cn(3600), "1 小时");
        assert_eq!(format_duration_cn(3660), "1 小时 1 分钟");
        assert_eq!(format_duration_cn(-5), "不到 1 分钟");
    }

    #[test]
    fn schedule_targets_restrict_rule_to_matching_devices() {
        let global_off = sched("夜间熄灯", Action::Off, "23:30", &Day::ALL);
        let mut fan_on = sched("风扇单独亮", Action::On, "23:40", &Day::ALL);
        fan_on.targets = vec!["DemoFan*".into()];
        let rules = vec![global_off, fan_on];
        let now = parse_naive("2026-12-25 23:45").unwrap();
        // 全局熄灯适用于所有设备；定向 On 只覆盖匹配的设备。
        assert!(evaluate_for_device(&rules, "Demo", "DemoFan 3", now).auto_on());
        assert!(!evaluate_for_device(&rules, "Demo", "LED Strip", now).auto_on());
        // 23:35 时定向 On 尚未到点，仍跟随全局熄灯。
        let earlier = parse_naive("2026-12-25 23:35").unwrap();
        assert!(!evaluate_for_device(&rules, "Demo", "DemoFan 3", earlier).auto_on());
        // 「厂商 名称」也可被通配符匹配；未命中任何规则的设备默认点亮。
        assert!(schedule_applies_to(&rules[1], "DemoFan", "3"));
        assert!(evaluate_for_device(&rules[1..], "Other", "NoRuleDevice", now).auto_on());
    }

    #[test]
    fn build_schedule_validates_and_normalizes_targets() {
        let ok = build_schedule("测试", Action::Off, "07:00", &Day::ALL, true, &[" Fan B ".into(), "Fan A".into()]).unwrap();
        assert_eq!(ok.targets, vec!["Fan A".to_string(), "Fan B".to_string()]);
        assert!(build_schedule("测试", Action::Off, "07:00", &Day::ALL, true, &["Fan A".into(), "fan a".into()]).is_err());
        assert!(build_schedule("测试", Action::Off, "07:00", &Day::ALL, true, &["   ".into()]).is_err());
        assert!(build_schedule("测试", Action::Off, "07:00", &Day::ALL, true, &vec!["x".into(); 65]).is_err());
    }
}
