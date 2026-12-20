//! Present bridge observations and signed CLI reads in the same account catalog.
use super::*;

pub(super) fn account(revision: &str, capture: Option<AccountSnapshot>) -> Account {
    Account {
        id: antigravity::ACCOUNT.into(),
        source_kind: Some(antigravity::KIND),
        name: "Google · Antigravity CLI".into(),
        scope: "当前 CLI 登录的模型组额度。Gemini 网页、移动应用和 API 项目分别计量。".into(),
        source_revision: revision.to_owned(),
        readable: true,
        account_type: "subscription".into(),
        provider_id: None,
        declared_for: vec![],
        upstream_account: None,
        routing_quota: None,
        official_url: None,
        state: "not_loaded".into(),
        read_scope: None,
        snapshot: capture,
        error: None,
        quota_history: None,
        codex_read: None,
        automatic: None,
        automatic_paused: false,
        retry_at: None,
    }
}

pub(super) fn merge_capture(capture: Option<AccountSnapshot>, row: &mut Account) {
    let time = |s: &AccountSnapshot| chrono::DateTime::parse_from_rfc3339(&s.as_of).ok();
    if let Some(capture) = capture
        && row
            .snapshot
            .as_ref()
            .is_none_or(|s| time(&capture) > time(s))
    {
        row.snapshot = Some(capture);
    }
    if let Some(snapshot) = &row.snapshot {
        row.state = if snapshot.windows.is_empty() {
            "not_available"
        } else if is_stale(snapshot) {
            "stale"
        } else {
            "ready"
        }
        .into();
    }
}

// Preserve the existing read_antigravity_cli response for native IPC clients.
// The request still traverses the shared throttling, lease and publication path.
pub(crate) async fn refresh_cli(state: AppState) -> ApiResult {
    let worker = state.clone();
    let revision = crate::blocking::run(move || antigravity::revision(&worker))
        .await
        .map_err(|_| err("来源状态暂不可用"))?
        .map_err(err)?;
    let Json(result) = refresh::refresh(
        State(state),
        Path(antigravity::ACCOUNT.to_owned()),
        Default::default(),
        Json(refresh::Refresh {
            automatic: None,
            expected_revision: revision.clone(),
        }),
    )
    .await?;
    let row = result["accounts"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["id"] == antigravity::ACCOUNT && r["sourceRevision"] == revision)
        })
        .ok_or_else(|| err("来源授权已变化，请重新读取"))?;
    let snapshot: AccountSnapshot =
        serde_json::from_value(row["snapshot"].clone()).map_err(|_| err("未返回 CLI 额度"))?;
    let observed =
        chrono::DateTime::parse_from_rfc3339(&snapshot.as_of).map_err(|_| err("额度时间无效"))?;
    let buckets:Vec<_>=snapshot.windows.into_iter().map(|w|json!({
        "id":w.label,"disabled":w.disabled,"remaining":w.remaining_percent.map(|p|p/100.),
        "amount":w.remaining_amount,"reset":w.resets_at.and_then(|t|chrono::DateTime::from_timestamp(t,0)).map(|t|t.to_rfc3339())
    })).collect();
    json_value(json!({"observedAtMs":observed.timestamp_millis(),"buckets":buckets}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(offset: i64, label: &str) -> AccountSnapshot {
        let mut v = AccountSnapshot::new("subscription", label);
        v.as_of = (chrono::Utc::now() - chrono::Duration::seconds(offset)).to_rfc3339();
        v.windows.push(local_agent_core::billing::QuotaWindow {
            id: "daily-0".into(),
            label: "daily".into(),
            used_percent: None,
            remaining_percent: None,
            resets_at: None,
            duration_mins: None,
            remaining_amount: Some(0),
            disabled: false,
        });
        v
    }
    #[test]
    fn bridge_and_cli_share_one_timeline_even_for_empty_or_stale_captures() {
        let mut row = account("scope", None);
        row.snapshot = Some(sample(20, "cli"));
        merge_capture(Some(sample(30, "older")), &mut row);
        assert_eq!(row.snapshot.as_ref().unwrap().source, "cli");
        assert_eq!(row.state, "ready");
        let mut empty = sample(10, "new login");
        empty.windows.clear();
        merge_capture(Some(empty), &mut row);
        assert!(row.snapshot.as_ref().unwrap().windows.is_empty());
        assert_eq!(row.state, "not_available");
        row.snapshot = None;
        merge_capture(Some(sample(301, "expired")), &mut row);
        assert_eq!(row.state, "stale");
    }

    #[test]
    fn a_newer_capture_never_reactivates_a_paused_automatic_read() {
        let temp = tempfile::tempdir().unwrap();
        let mut billing = Billing::new(temp.path().to_owned(), temp.path());
        let row = account("active", Some(sample(2, "bridge")));
        let key = RefreshKey::new(
            &row,
            Some(billing.sources.lease(antigravity::KIND).unwrap().epoch),
        );
        billing.failures.insert(
            row.id.clone(),
            (
                key,
                antigravity::QUOTA_DENIED.into(),
                chrono::Utc::now().timestamp_millis() - 4000,
            ),
        );
        let projected = billing.catalog(None, &[], &[], vec![row]).pop().unwrap();
        assert_eq!(projected.state, "ready");
        assert!(projected.error.is_none());
        assert!(projected.automatic_paused);
    }
}
