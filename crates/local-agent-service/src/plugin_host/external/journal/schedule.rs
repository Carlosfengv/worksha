//! The host owns calendar boundaries and durable, per-period watermarks.
//! Selection and writing instructions come from the plugin.
use super::{
    Checked, Connection, DateTime, JournalCadence as C, Local, Result, Utc, fail, params,
    parse_cadence, parse_rfc3339_utc,
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use std::ops::Range;

#[derive(Debug, Clone)]
pub(super) struct Schedule {
    pub cadence: C,
    enabled_at: DateTime<Utc>,
    watermark: Option<DateTime<Utc>>,
    retry_at: Option<DateTime<Utc>>,
}

pub(super) fn load(db: &Connection, plugin: &str) -> Result<Vec<Schedule>> {
    let mut stmt = db.prepare("SELECT cadence,enabled_at,last_window_end,retry_at FROM ext_journal_schedules
        WHERE plugin_id=?1 AND enabled=1 ORDER BY CASE cadence WHEN 'daily' THEN 0 WHEN 'weekly' THEN 1 WHEN 'monthly' THEN 2 ELSE 3 END")
        .checked("invalid_record")?;
    let rows = stmt
        .query_map([plugin], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .checked("invalid_record")?;
    rows.map(|row| {
        let (cadence, since, last, retry) = row.checked("invalid_record")?;
        let parse = |raw: &str| parse_rfc3339_utc(Some(raw)).ok_or(fail("invalid_record"));
        Ok(Schedule {
            cadence: parse_cadence(&cadence).ok_or(fail("invalid_record"))?,
            enabled_at: parse(&since)?,
            watermark: last.as_deref().map(parse).transpose()?,
            retry_at: retry.as_deref().map(parse).transpose()?,
        })
    })
    .collect()
}

pub(super) fn save(db: &Connection, plugin: &str, periods: &[C]) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    for row in load(db, plugin)? {
        if !periods.contains(&row.cadence) {
            db.execute(
                "UPDATE ext_journal_schedules SET enabled=0 WHERE plugin_id=?1 AND cadence=?2",
                params![plugin, row.cadence.as_str()],
            )
            .checked("unavailable")?;
        }
    }
    for period in periods {
        db.execute("INSERT INTO ext_journal_schedules(plugin_id,cadence,enabled,enabled_at)
            VALUES(?1,?2,1,?3) ON CONFLICT(plugin_id,cadence) DO UPDATE SET enabled=1,enabled_at=excluded.enabled_at WHERE enabled=0",
            params![plugin,period.as_str(),now]).checked("unavailable")?;
    }
    Ok(())
}

pub(super) fn advance(db: &Connection, plugin: &str, cadence: C, end: DateTime<Utc>) -> Result<()> {
    let changed = db
        .execute(
            "UPDATE ext_journal_schedules SET last_window_end=?3,retry_at=NULL
        WHERE plugin_id=?1 AND cadence=?2 AND enabled=1
        AND (last_window_end IS NULL OR julianday(last_window_end)<julianday(?3))",
            params![plugin, cadence.as_str(), end.to_rfc3339()],
        )
        .checked("unavailable")?;
    if changed != 1 {
        return Err(fail("stale_snapshot"));
    }
    Ok(())
}

pub(super) fn calendar(cadence: C) -> bool {
    matches!(cadence, C::Daily | C::Weekly | C::Monthly)
}

fn day_start(day: NaiveDate, cadence: C) -> NaiveDate {
    match cadence {
        C::Monthly => day.with_day(1).unwrap(),
        C::Weekly => day - Duration::days(day.weekday().num_days_from_monday().into()),
        _ => day,
    }
}

// Pick the first occurrence of an ambiguous boundary. A skipped local clock
// value belongs to the first valid instant following the gap.
fn resolve(wall: NaiveDateTime) -> DateTime<Utc> {
    (0..=1440)
        .find_map(|m| {
            Local
                .from_local_datetime(&(wall + Duration::minutes(m)))
                .earliest()
        })
        .expect("a local boundary must resolve within a day")
        .to_utc()
}

pub(super) fn current_start(now: DateTime<Utc>, cadence: C) -> DateTime<Utc> {
    if calendar(cadence) {
        resolve(day_start(now.with_timezone(&Local).date_naive(), cadence).into())
    } else {
        now - Duration::seconds(cadence.fixed_seconds().expect("fixed hour interval"))
    }
}

pub(super) fn completed(now: DateTime<Utc>, cadence: C, scheduled: bool) -> Range<DateTime<Utc>> {
    if calendar(cadence) {
        let minute = match cadence {
            C::Weekly => 10,
            C::Monthly => 20,
            _ => 0,
        };
        let delay = if scheduled {
            Duration::minutes(480 + minute)
        } else {
            Duration::zero()
        };
        let date = (now.with_timezone(&Local).naive_local() - delay).date();
        let end = day_start(date, cadence);
        let start = day_start(end.pred_opt().unwrap(), cadence);
        return resolve(start.into())..resolve(end.into());
    }
    let clock = now - Duration::minutes(if scheduled { 3 } else { 0 });
    let local = clock.with_timezone(&Local);
    let step = Duration::seconds(cadence.fixed_seconds().expect("hour interval"));
    if step == Duration::hours(1) {
        // During a fall-back, keep the two distinct occurrences of 01:00.
        let end = clock
            - Duration::minutes(local.minute().into())
            - Duration::seconds(local.second().into())
            - Duration::nanoseconds(local.nanosecond().into());
        return end - step..end;
    }
    let wall = local.naive_local().date().and_hms_opt(0, 0, 0).unwrap()
        + Duration::hours(i64::from(local.hour()) / step.num_hours() * step.num_hours());
    resolve(wall - step)..resolve(wall)
}

// Only the latest closed period of each kind is eligible after sleep.
// Re-evaluate after every publication because it advances the grant revision.
pub(super) fn due(rows: &[Schedule], now: DateTime<Utc>) -> Option<(C, Range<DateTime<Utc>>)> {
    rows.iter().find_map(|row| {
        if row.retry_at.is_some_and(|retry| now < retry) {
            return None;
        }
        let window = completed(now, row.cadence, true);
        (window.end > row.enabled_at && row.watermark.is_none_or(|last| last < window.end))
            .then_some((row.cadence, window))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(when: &str) -> DateTime<Utc> {
        resolve(NaiveDateTime::parse_from_str(when, "%Y-%m-%d %H:%M").unwrap())
    }

    #[test]
    fn closed_periods_respect_the_clock_and_civil_calendar() {
        // A Monday which is also the first of a month.
        let now = at("2026-06-01 08:20");
        let midnight = at("2026-06-01 00:00");
        assert_eq!(
            completed(now, C::Daily, true),
            at("2026-05-31 00:00")..midnight
        );
        assert_eq!(
            completed(now, C::Weekly, true),
            at("2026-05-25 00:00")..midnight
        );
        assert_eq!(
            completed(now, C::Monthly, true),
            at("2026-05-01 00:00")..midnight
        );
        for (c, t) in [
            (C::Daily, "07:59"),
            (C::Weekly, "08:09"),
            (C::Monthly, "08:19"),
        ] {
            let early = at(&format!("2026-06-01 {t}"));
            assert!(completed(early, c, true).end < midnight);
            assert_eq!(completed(early, c, false).end, midnight);
            assert_eq!(current_start(early, c), midnight);
        }
        assert_eq!(
            completed(at("2024-03-01 08:20"), C::Monthly, true).start,
            at("2024-02-01 00:00")
        );
        assert_eq!(
            completed(at("2027-01-01 12:00"), C::Monthly, true).start,
            at("2026-12-01 00:00")
        );
        assert_eq!(
            completed(at("2026-06-01 08:02"), C::Hourly1, true).end,
            at("2026-06-01 07:00")
        );
        assert_eq!(
            completed(at("2026-06-01 08:03"), C::Hourly4, true),
            at("2026-06-01 04:00")..at("2026-06-01 08:00")
        );
    }

    #[test]
    fn independent_progress_skips_old_hours_and_survives_disabling_and_restart() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE platform_meta(id,schema_version,main_store_id);
            CREATE TABLE ext_journal_configs(plugin_id TEXT PRIMARY KEY,cadence TEXT,updated_at TEXT,last_window_end TEXT);
            INSERT INTO ext_journal_configs VALUES('p','manual','2026-01-01T00:00:00Z',NULL);").unwrap();
        db.execute_batch(include_str!("../platform_v9.sql"))
            .unwrap();
        assert!(load(&db, "p").unwrap().is_empty());
        let all = [C::Hourly1, C::Daily, C::Weekly, C::Monthly];
        save(&db, "p", &all).unwrap();
        db.execute(
            "UPDATE ext_journal_schedules SET enabled_at='2026-01-01T00:00:00Z'",
            [],
        )
        .unwrap();
        let now = at("2026-06-01 08:20");
        let mut paused = load(&db, "p").unwrap();
        paused[0].retry_at = Some(now + Duration::minutes(10));
        assert_eq!(due(&paused, now).unwrap().0, C::Weekly);
        assert_eq!(
            due(&paused, now + Duration::minutes(10)).unwrap().0,
            C::Daily
        );
        for expected in [C::Daily, C::Weekly, C::Monthly, C::Hourly1] {
            let (c, window) = due(&load(&db, "p").unwrap(), now).unwrap();
            assert_eq!(c, expected);
            assert_eq!(window, completed(now, c, true));
            advance(&db, "p", c, window.end).unwrap();
            assert!(advance(&db, "p", c, window.end).is_err());
        }
        assert!(due(&load(&db, "p").unwrap(), now).is_none());
        save(&db, "p", &[C::Daily]).unwrap();
        assert!(due(&load(&db, "p").unwrap(), now + Duration::hours(1)).is_none());
        save(&db, "p", &all).unwrap();
        let rows = load(&db, "p").unwrap();
        assert!(rows.iter().all(|r| r.watermark.is_some()));
        assert!(due(&rows, now).is_none());
    }
}
