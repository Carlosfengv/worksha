//! A fixed, half-open interval. The ISO 8601 interval is a single scalar so the
//! desktop JSON commands and the service's flat GET queries share one type.
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeWindow {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl TryFrom<String> for TimeWindow {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let (start, end) = value.split_once('/').ok_or("缺少起止时间")?;
        let parse = |s: &str| {
            DateTime::parse_from_rfc3339(s)
                .map(|at| at.to_utc())
                .map_err(|_| "时间格式无效")
        };
        let (start, end) = (parse(start)?, parse(end)?);
        if start.timestamp_millis() >= end.timestamp_millis() {
            return Err("结束时间须晚于开始时间");
        }
        Ok(Self { start, end })
    }
}

impl From<TimeWindow> for String {
    fn from(window: TimeWindow) -> Self {
        let iso = |at: DateTime<Utc>| {
            let precision = if at.timestamp_subsec_nanos().is_multiple_of(1_000_000) {
                SecondsFormat::Millis
            } else {
                SecondsFormat::AutoSi
            };
            at.to_rfc3339_opts(precision, true)
        };
        format!("{}/{}", iso(window.start), iso(window.end))
    }
}

// Keep existing cursors stable for relative periods. A fixed interval occupies
// the same position as the old numeric day count in the cache fingerprint.
pub(crate) fn period_key(days: Option<u16>, window: Option<TimeWindow>) -> serde_json::Value {
    match window {
        Some(fixed) => serde_json::Value::String(fixed.into()),
        None => serde_json::json!(days),
    }
}

impl TimeWindow {
    pub fn contains(&self, time: DateTime<Utc>) -> bool {
        self.start <= time && time < self.end
    }

    pub fn matches(&self, time: Option<&str>) -> bool {
        time.and_then(|t| t.parse().ok())
            .is_some_and(|t| self.contains(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_time_window_rejects_invalid_or_conflicting_filters() {
        for invalid in [
            "",
            "2026-10-02/2026-10-03",
            "2026-10-02T00:00:00Z/",
            "2026-10-02T01:30:00Z/2026-10-02T01:30:00Z",
            "2026-10-03T00:00:00Z/2026-10-02T00:00:00Z",
            "2026-02-30T00:00:00Z/2026-03-05T00:00:00Z",
        ] {
            assert!(serde_json::from_value::<TimeWindow>(json!(invalid)).is_err());
        }
        let period = "2026-10-02T01:30:00.000Z/2026-10-03T00:00:00.000Z";
        let fixed: TimeWindow = serde_json::from_value(json!(period)).unwrap();
        assert_eq!(json!(fixed), period);
        assert!(fixed.matches(Some("2026-10-02T09:30:00+08:00")));
        assert!(fixed.matches(Some("2026-10-02T23:59:59.999999Z")));
        assert!(!fixed.matches(Some("2026-10-03T00:00:00Z")));
        assert!(!fixed.matches(None));
        let mut query: crate::observation::OverviewQuery = serde_json::from_value(json!({
            "metric":"calls", "source":"gateway","dimension":"agent","range":24,"window":period
        }))
        .unwrap();
        assert!(query.validate().is_err());
        query.range = 0;
        assert!(query.validate().is_ok());
        query.window = None;
        assert!(query.validate().is_err());
        query.range = 72;
        assert!(query.validate().is_ok());
    }
}
