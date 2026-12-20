//! A manual grant never opts a source into scheduled network reads.
use super::*;
use local_agent_core::providers::subscription::MINIMAX_PLAN;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    scope: String,
    generation: String,
}

fn path(billing: &Billing, account: &Account) -> PathBuf {
    billing.directory.join(format!(
        "automatic-{}.json",
        files::hash(account.id.as_bytes())
    ))
}

fn scope(billing: &Billing, account: &Account) -> Option<String> {
    if !account.readable
        || account.source_revision.is_empty()
        || account.account_type != "subscription"
    {
        return None;
    }
    let binding = match account.source_kind? {
        "codex" => codex::authorized_generation(
            &billing.directory,
            &billing.home,
            &account.source_revision,
        )?,
        antigravity::KIND => billing
            .sources
            .lease(antigravity::KIND)
            .ok()?
            .epoch
            .to_string(),
        MINIMAX_PLAN => account.read_scope.clone()?,
        _ => return None,
    };
    Some(files::hash(
        &serde_json::to_vec(&(&account.id, &account.source_revision, binding)).ok()?,
    ))
}

pub(super) fn generation(billing: &Billing, account: &Account) -> Option<String> {
    let expected = scope(billing, account)?;
    if account.id == antigravity::ACCOUNT {
        return billing
            .run_grant
            .as_ref()
            .filter(|(_, g)| g.scope == expected)
            .map(|(_, g)| g.generation.clone());
    }
    let record = files::read(&path(billing, account)).ok()?;
    if record.stamp.mode != 0o600 {
        return None;
    }
    let grant: Grant = serde_json::from_slice(record.bytes.as_deref()?).ok()?;
    (grant.scope == expected && !grant.generation.is_empty()).then_some(grant.generation)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Change {
    expected_revision: String,
    enabled: bool,
}

pub(crate) async fn set_automatic(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    Json(change): Json<Change>,
) -> ApiResult {
    crate::blocking::management(move || {
        let account = catalog(&state)?
            .into_iter()
            .find(|a| a.id == id && a.source_revision == change.expected_revision)
            .ok_or_else(|| err("额度来源已改变，请重新读取目录"))?;
        let mut billing = state.billing.lock().map_err(|_| err("额度服务暂不可用"))?;
        let scope =
            scope(&billing, &account).ok_or_else(|| err("此来源尚未授权或不支持自动更新"))?;
        let grant = Grant {
            scope,
            generation: if change.enabled {
                uuid::Uuid::new_v4().to_string()
            } else {
                String::new()
            },
        };
        if account.id == antigravity::ACCOUNT {
            let run = desktop_run(&headers).ok_or_else(|| err("自动更新仅支持当前桌面会话"))?;
            billing.run_grant = change.enabled.then_some((run, grant));
            return json_value(json!({"enabled":change.enabled}));
        }
        let bytes = serde_json::to_vec(&grant).map_err(|_| err("授权格式无效"))?;
        files::private_dir(&billing.directory)
            .and_then(|_| files::atomic_write(&path(&billing, &account), &bytes, 0o600))
            .map_err(|_| err("自动更新设置未能保存"))?;
        json_value(json!({"enabled":change.enabled}))
    })
    .await
}
