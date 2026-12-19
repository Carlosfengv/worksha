use crate::{ApiResult, AppState, blocking, error, json_value};
use axum::{Json, extract::State};
use local_agent_core::sessions::storage::{Batch, Settings};
use reqwest::header::HeaderValue;
use serde::Deserialize;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Update {
    store_id: String,
    revision: u64,
    value: Settings,
    password: Option<Zeroizing<String>>,
    #[serde(default)]
    rebuild: bool,
}

pub(crate) async fn status(State(state): State<AppState>) -> ApiResult {
    blocking::query(state.query_capacity.clone(), move || {
        json_value(state.sessions.storage_status().map_err(error)?)
    })
    .await
}

pub(crate) async fn save(State(state): State<AppState>, Json(update): Json<Update>) -> ApiResult {
    blocking::management(move || {
        state.session_work.ensure_open()?;
        update.value.validate().map_err(error)?;
        let secret = if let Some(pass) = update.password {
            if update.value.clickhouse.is_none()
                || pass.is_empty()
                || pass.len() > 4096
                || HeaderValue::from_bytes(pass.as_bytes()).is_err()
            {
                return Err(error("ClickHouse 密码格式无效".into()));
            }
            let nonce = uuid::Uuid::new_v4().to_string();
            let account = update
                .value
                .clickhouse
                .as_ref()
                .ok_or_else(|| error("缺少同步目标".into()))?
                .credential_account(&nonce);
            state
                .credentials
                .set(&account, pass.as_bytes())
                .map_err(|_| error("ClickHouse 凭据无法存入系统钥匙串".into()))?;
            Some((nonce, account))
        } else {
            None
        };
        match state.sessions.save_storage(
            &update.store_id,
            update.revision,
            update.value,
            secret.as_ref().map(|(nonce, _)| nonce.clone()),
            update.rebuild,
        ) {
            Ok(old) => {
                if let Some(old) = old {
                    let _ = state.credentials.delete(&old);
                }
            }
            Err(reason) => {
                if let Some((_, new)) = secret {
                    let _ = state.credentials.delete(&new);
                }
                return Err(error(reason));
            }
        }
        crate::sessions::work::after_source_change(&state, None)?;
        json_value(state.sessions.storage_status().map_err(error)?)
    })
    .await
}

// Only the built-in collector starts this loop. A missing destination never
// opens a socket. The HTTP path and SQL are fixed; credentials cannot redirect.
async fn send(state: &AppState, batch: &Batch) -> Result<(), String> {
    let dest = &batch.destination;
    dest.validate()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(4))
        .build()
        .map_err(|_| "无法启动 ClickHouse 连接")?;
    let key = if let Some(reference) = &batch.secret {
        let vault = state.credentials.clone();
        let account = reference.clone();
        let pass = tokio::task::spawn_blocking(move || vault.get(&account))
            .await
            .map_err(|_| "无法读取同步凭据")?
            .map_err(|_| "请重新保存 ClickHouse 凭据")?;
        let mut value = HeaderValue::from_bytes(&pass).map_err(|_| "同步凭据无效")?;
        value.set_sensitive(true);
        Some(value)
    } else {
        None
    };
    let create = "CREATE TABLE IF NOT EXISTS worksha_native_usage_v1 (scope String,session_key String,agent LowCardinality(String),version UInt64,groups String) ENGINE=ReplacingMergeTree(version) ORDER BY (scope,session_key)";
    let insert = "INSERT INTO worksha_native_usage_v1 FORMAT JSONEachRow";
    for (query, body) in [(create, ""), (insert, &batch.body)] {
        if !state.sessions.export_allowed(batch) {
            return Err("同步授权已更新".into());
        }
        let mut request = client
            .post(&dest.url)
            .header("X-ClickHouse-User", &dest.user)
            .query(&[
                ("database", dest.database.as_str()),
                ("wait_end_of_query", "1"),
                ("query", query),
            ])
            .body(body.to_owned());
        if let Some(key) = &key {
            request = request.header("X-ClickHouse-Key", key.clone())
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| "ClickHouse 连接失败，将自动重试")?;
        if !response.status().is_success()
            || response
                .headers()
                .contains_key("x-clickhouse-exception-code")
        {
            return Err(format!(
                "ClickHouse 写入失败（HTTP {}），将自动重试",
                response.status().as_u16()
            ));
        }
        // CREATE and INSERT return no rows. A truncated reply or an exception
        // appended to a 200 response cannot acknowledge a batch.
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "同步响应中断，将自动重试")?
        {
            if !chunk.iter().all(u8::is_ascii_whitespace) {
                return Err("ClickHouse 返回异常，将自动重试".into());
            }
        }
    }
    Ok(())
}
pub(crate) async fn run(state: AppState, runtime: crate::runtime::Runtime) {
    let mut delay = 2;
    loop {
        tokio::select! {_=runtime.stopped()=>return,_=tokio::time::sleep(Duration::from_secs(delay))=>{}}
        let sessions = state.sessions.clone();
        let Ok(Some(batch)) = tokio::task::spawn_blocking(move || match sessions.export_batch() {
            Ok(batch) => batch,
            Err(error) => {
                sessions.report_export_error(error);
                None
            }
        })
        .await
        else {
            delay = 5;
            continue;
        };
        let result = tokio::select! {_=runtime.stopped()=>return,r=send(&state,&batch)=>r};
        delay = if result.is_ok() {
            1
        } else {
            (delay * 2).clamp(10, 300)
        };
        let sessions = state.sessions.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = sessions.finish_export(&batch, result.err()) {
                sessions.report_export_error(error);
            }
        })
        .await;
    }
}
