mod agent_adapters;
mod agent_connections;
mod api;
mod associated_costs;
mod billing;
mod blocking;
mod connections;
mod daemon;
mod domain;
mod gateway;
mod grok;
mod iam;
mod lan;
mod local_tokens;
mod model_services;
mod model_usage;
mod observation;
mod plugin_host;
mod projects;
mod provider_connect;
mod provider_models;
mod provider_usage;
mod providers;
mod routes;
mod runtime;
mod sessions;
mod settings;
mod state;
mod task_memory;
mod tasks;
mod workbench;
use api::{ApiResult, error, json_value, native_error};
use local_agent_core::Store;
use state::AppState;
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--workbench-opencode") {
        return workbench::supervise();
    }
    if std::env::args().nth(1).as_deref() == Some("--workbench-claude") {
        return workbench::supervise_claude();
    }
    if std::env::args().nth(1).as_deref() == Some("--vault-worker") {
        local_agent_core::providers::vault::run_worker()?;
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--credential") {
        use local_agent_core::providers::vault::Vault;
        let reference = std::env::args()
            .nth(2)
            .ok_or("Missing credential reference")?;
        uuid::Uuid::parse_str(&reference).map_err(|_| "Invalid credential reference")?;
        let secret = local_agent_core::providers::vault::SystemVault
            .get(&reference)
            .map_err(|_| "Credential unavailable")?;
        std::io::stdout().write_all(&secret)?;
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--plugin-worker") {
        let path = PathBuf::from(std::env::args().nth(2).ok_or("Missing package")?);
        let digest = std::env::args().nth(3).ok_or("Missing digest")?;
        if let Err(error) = plugin_host::external::worker::run(&path, &digest) {
            eprintln!("plugin-worker: {}", error.code);
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--plugin-sdk") {
        #[cfg(feature = "plugin-sdk")]
        {
            plugin_host::external::sdk::run(std::env::args().skip(2).collect())?;
            return Ok(());
        }
        #[cfg(not(feature = "plugin-sdk"))]
        return Err("plugin-sdk is disabled in production desktop builds".into());
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(service_main())
}
async fn service_main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--read-mcp-config") {
        let path =
            std::path::PathBuf::from(std::env::args().nth(2).ok_or("Missing MCP config path")?);
        match local_agent_core::sessions::read_config_worker(&path) {
            Ok(value) => {
                std::io::stdout().write_all(&serde_json::to_vec(&value)?)?;
                return Ok(());
            }
            Err(_) => std::process::exit(1),
        }
    }
    local_agent_core::sessions::install_reader_worker(std::env::current_exe()?);
    if std::env::args().nth(1).as_deref() == Some("--claude-quota-stdin") {
        let directory = PathBuf::from(std::env::args().nth(2).ok_or("Missing quota directory")?);
        match std::env::args().nth(3).as_deref() {
            None => billing::capture_stdin(&directory)?,
            Some("--managed") => {
                let settings =
                    PathBuf::from(std::env::args().nth(4).ok_or("Missing Claude settings")?);
                let generation = std::env::args()
                    .nth(5)
                    .ok_or("Missing statusLine generation")?;
                billing::capture_managed_stdin(&directory, &settings, &generation)?;
            }
            Some(_) => return Err("Invalid Claude quota reader argument".into()),
        }
        return Ok(());
    }
    let Some(options) = daemon::command(std::env::args().skip(1).collect()).await? else {
        return Ok(());
    };
    agent_adapters::validate_directory()?;
    let directory = options.directory;
    let runtime_guard = local_agent_core::runtime::ServiceGuard::acquire(&directory)
        .map_err(|error| error.message)?;
    #[cfg(not(debug_assertions))]
    if std::env::var_os("LOCAL_AGENT_TEST_MEMORY_VAULT").is_some()
        || std::env::var_os("LOCAL_AGENT_TEST_IDLE_AGENTS").is_some()
    {
        return Err("Test fixtures require the dedicated debug test service".into());
    }
    let token = if options.persistent {
        daemon::token(&directory)?
    } else {
        std::env::var("LOCAL_AGENT_SERVICE_TOKEN").map_err(|_| "Missing service token")?
    };
    if token.len() < 32 {
        return Err("Invalid service token".into());
    }
    // Also respect the gateway lock held by older bundles before opening stores
    // or installing helpers; their pre-discovery service cannot be adopted.
    let (gateway, gateway_listener) = gateway::Gateway::bind(&directory).await?;
    let lan_listener = if options.persistent {
        gateway.lan.bind().await?
    } else {
        if gateway.lan.config.is_some() {
            return Err("此目录属于常驻网关，请通过 gateway start 启动".into());
        }
        None
    };
    let installed_upgrade = !options.persistent
        && std::env::var_os("LOCAL_AGENT_DATA_DIR").is_none()
        && local_agent_core::runtime::packaged_desktop_upgrade()
        && local_agent_core::runtime::desktop_data_dir(local_agent_core::runtime::DESKTOP_ID)
            .is_ok_and(|path| path == directory);
    if installed_upgrade
        || directory
            == dirs::home_dir()
                .ok_or("Missing home")?
                .join("Library/Application Support/app.localagent.desktop")
    {
        local_agent_core::providers::vault::install_worker()
            .map_err(|e| format!("钥匙串助手初始化失败：{}", e.message))?;
    }
    let store = Store::open(&directory)?;
    store.budget_recover().map_err(|e| e.message)?;
    store
        .interrupt_service_cooldown_probes(chrono::Utc::now().timestamp_millis())
        .map_err(|e| e.message)?;
    store
        .interrupt_service_quota_probes(chrono::Utc::now().timestamp_millis())
        .map_err(|e| e.message)?;
    gateway.validate_token_owners(&store)?;
    gateway
        .lan
        .ensure_store(&store.database_id().map_err(|e| e.message)?)?;
    let source_home = std::env::var_os("LOCAL_AGENT_SOURCE_HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or("Missing user home")?;
    let provider_vault: Arc<dyn local_agent_core::providers::vault::Vault> = {
        #[cfg(debug_assertions)]
        if std::env::var("LOCAL_AGENT_TEST_MEMORY_VAULT").as_deref() == Ok("1") {
            if !source_home.starts_with(std::env::temp_dir().canonicalize()?)
                || source_home == dirs::home_dir().unwrap_or_default()
            {
                return Err("Test vault requires an isolated temporary source home".into());
            }
            Arc::new(local_agent_core::providers::vault::MemoryVault::default())
        } else {
            Arc::new(local_agent_core::providers::vault::SystemVault)
        }
        #[cfg(not(debug_assertions))]
        {
            Arc::new(local_agent_core::providers::vault::SystemVault)
        }
    };
    let provider_manager = local_agent_core::providers::ProviderManager::new(
        source_home.clone(),
        &directory,
        std::env::current_exe()?,
        provider_vault.clone(),
    )
    .map_err(|e| e.message)?;
    let default_profile = if options.persistent {
        local_agent_core::plugin::builtin::Profile::Background
    } else {
        local_agent_core::plugin::builtin::Profile::Desktop
    };
    let composition = store.builtin_composition(default_profile)?;
    let (readonly, source_plugins) =
        match plugin_host::ReadonlyRuntime::compose(default_profile, &composition.composition) {
            Ok(composed) => composed,
            Err(problem) => {
                let composed = plugin_host::ReadonlyRuntime::compose(
                    default_profile,
                    &local_agent_core::plugin::builtin::Composition {
                        profile: local_agent_core::plugin::builtin::Profile::Recovery,
                        disabled_plugin_ids: vec![],
                        opted_in_plugin_ids: vec![],
                        removed_plugin_ids: vec![],
                    },
                )?;
                composed.0.configuration()?.problem = Some(problem.code.into());
                composed
            }
        };
    let readonly = Arc::new(readonly);
    let mut billing =
        billing::Billing::with_sources(source_home.clone(), &directory, readonly.accounts.clone());
    billing.restore_openrouter(&store);
    let billing = Arc::new(Mutex::new(billing));
    let workbench = if options.persistent
        || !plugin_host::features::mounted(&readonly.host, "builtin.workbench")
    {
        None
    } else {
        match workbench::Workbench::open(&directory, source_home.clone()) {
            Ok(bench) => Some(bench),
            Err(problem) => {
                eprintln!("工作台无法打开: {problem}");
                None
            }
        }
    };
    let sessions = Arc::new(
        local_agent_core::sessions::NativeSessions::with_source_plugins(
            source_home.clone(),
            &store.native_sources()?,
            source_plugins,
        )
        .with_usage_cache(&directory),
    );
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    let iam = Arc::new(iam::Iam::new(store.iam_enabled()?));
    let store_readers = crate::blocking::StoreReaders::new(&store)?;
    let writer = local_agent_core::StoreWriter::new(store);
    {
        let store = writer.lock().map_err(|_| "凭据恢复账本暂不可用")?;
        let id = store.database_id().map_err(|e| e.message)?;
        let scope = store.credential_scope(&id).map_err(|e| e.message)?;
        provider_manager
            .bind_legacy_credential_source(&scope)
            .map_err(|e| e.message)?;
    }
    let state = AppState {
        iam,
        workbench: workbench.clone(),
        provider_adapters: provider_models::adapters::builtin(),
        provider_client: state::provider_client().map_err(|_| "无法建立模型连接服务")?,
        credentials: provider_vault.clone(),
        plugins: Arc::new(
            plugin_host::external::Manager::with_control_writer(
                &directory,
                provider_vault,
                writer.clone(),
            )
            .with_bundled_dsh(&source_home, &directory),
        ),
        readonly: readonly.clone(),
        billing,
        gateway: Arc::new(gateway),
        store_readers,
        store: writer,
        token: Arc::new(token),
        host: Arc::new(address.to_string()),
        sessions,
        session_work: Arc::new(sessions::work::SessionWork::default()),
        providers: Arc::new(Mutex::new(provider_manager)),
        verification_capacity: Arc::new(tokio::sync::Semaphore::new(2)),
        query_capacity: blocking::query_capacity(),
        listeners: Arc::new(Mutex::new(Default::default())),
        observation: Arc::new(observation::Observation::new(
            &directory,
            &address.to_string(),
        )?),
    };
    state.readonly.bind_resources(&state)?;
    if installed_upgrade
        && providers::ensure_write_enabled(&state).is_ok()
        && plugin_host::features::active(&state, "builtin.agents")
    {
        let current = state.clone();
        let data = directory.clone();
        if let Ok(Err(error)) =
            blocking::run(move || gateway::upgrade::restore(&current, &data)).await
        {
            eprintln!("旧 OpenCode 网关暂未接续（{}）", error.code);
        }
    }
    let identity = runtime_guard.publish_mode(
        address.port(),
        state.token.as_ref().clone(),
        env!("CARGO_PKG_VERSION"),
        options.persistent,
    )?;
    let runtime = runtime::Runtime::new(identity);
    let app = routes::management(state.clone()).merge(runtime.routes(state.clone()));
    if installed_upgrade {
        tokio::spawn(gateway::upgrade::run(
            state.clone(),
            runtime.clone(),
            directory.clone(),
        ));
    }
    tokio::spawn(agent_adapters::connection::lifecycle::run(
        state.clone(),
        runtime.clone(),
    ));
    // Installing jobs does not start a disabled collector. A background/recovery
    // combination can later activate its declared scopes without a UI runtime.
    tasks::start(&state);
    tokio::spawn(settings::native_storage::run(
        state.clone(),
        runtime.clone(),
    ));
    tokio::spawn(task_memory::run(state.clone(), runtime.clone()));
    tokio::spawn(task_memory::Models::run(
        state.clone(),
        runtime.clone(),
        directory.join("task-memory-models"),
    ));
    state.observation.telemetry.start_retention(runtime.clone());
    tokio::spawn(observation::model_latency::run(
        state.clone(),
        runtime.clone(),
    ));
    tokio::spawn(plugin_host::external::platform::run_sources(
        state.clone(),
        runtime.clone(),
    ));
    tokio::spawn(plugin_host::external::platform::run_sinks(
        state.clone(),
        runtime.clone(),
    ));
    tokio::spawn(plugin_host::external::platform::run_journals(
        state.clone(),
        runtime.clone(),
    ));
    if !options.persistent {
        let restore_state = state.clone();
        let lifecycle = runtime.clone();
        tokio::spawn(async move {
            let intake = &restore_state.readonly.intake;
            loop {
                if let Some(permit) = intake.acquire_for(None)
                    && plugin_host::features::mounted(
                        &restore_state.readonly.host,
                        "builtin.overview",
                    )
                {
                    if let Err(error) = plugin_host::intake::ACTIVE_JOB
                        .scope(
                            Arc::new(permit),
                            restore_state.plugins.restore_saved_sources(
                                intake.clone(),
                                restore_state.sessions.home(),
                            ),
                        )
                        .await
                    {
                        eprintln!("会话来源未恢复（{}）。", error.code);
                    }
                    break;
                }
                tokio::select! { _ = lifecycle.stopped() => break, _ = tokio::time::sleep(std::time::Duration::from_secs(15)) => {} }
            }
        });
    }
    println!(
        "{}",
        serde_json::json!({"port":address.port(), "version":env!("CARGO_PKG_VERSION")})
    );
    std::io::stdout().flush()?;
    let observation = state.observation.clone();
    let source_plugins = state.sessions.clone();
    let session_work = state.session_work.clone();
    let external_plugins = state.plugins.clone();
    let lan_app = routes::lan(state.clone());
    let gateway_app = routes::gateway(state);
    let signal_runtime = runtime.clone();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut termination) => {
                    tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = termination.recv() => {} }
                }
                Err(_) => {
                    let _ = tokio::signal::ctrl_c().await;
                }
            }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
        signal_runtime.stop();
    });
    let servers = async {
        tokio::try_join!(
            axum::serve(gateway_listener, gateway_app).with_graceful_shutdown({
                let runtime = runtime.clone();
                async move { runtime.stopped().await }
            }),
            axum::serve(listener, app).with_graceful_shutdown({
                let runtime = runtime.clone();
                async move { runtime.stopped().await }
            }),
            async {
                if let Some(listener) = lan_listener {
                    axum::serve(
                        listener,
                        lan_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                    )
                    .with_graceful_shutdown({
                        let runtime = runtime.clone();
                        async move { runtime.stopped().await }
                    })
                    .await
                } else {
                    Ok(())
                }
            },
        )
    };
    let stop_readers = || {
        if let Some(workbench) = &workbench {
            workbench.stop();
        }
        session_work.stop();
        external_plugins.stop();
        readonly.stop();
        if let Err(error) = source_plugins.stop_source_plugins() {
            eprintln!("{}", error.message);
        }
    };
    let draining_at = {
        tokio::pin!(servers);
        tokio::select! {
            result = &mut servers => { let started = std::time::Instant::now(); stop_readers(); result?; started },
            _ = runtime.stopped() => {
                let started = std::time::Instant::now(); stop_readers();
                let remaining = std::time::Duration::from_secs(10).saturating_sub(started.elapsed());
                match tokio::time::timeout(remaining, &mut servers).await {
                    Ok(result) => { result?; },
                    Err(_) => observation.interrupt_active(),
                }
                started
            }
        }
    };
    if let Some(workbench) = &workbench {
        workbench.drain(std::time::Duration::from_secs(6)).await;
    }
    let remaining = std::time::Duration::from_secs(10).saturating_sub(draining_at.elapsed());
    if !readonly.collectors.drain(remaining).await {
        eprintln!("只读采集器已取消，排空预算已用尽");
    }
    let remaining = std::time::Duration::from_secs(10).saturating_sub(draining_at.elapsed());
    if !external_plugins.drain_workers(remaining).await {
        eprintln!("外部插件 Worker 尚未排空");
    }
    let remaining = std::time::Duration::from_secs(10).saturating_sub(draining_at.elapsed());
    if !session_work.drain(remaining).await {
        eprintln!("会话清理工作尚未排空，来源读取已停止");
    }
    observation
        .telemetry
        .drain(std::time::Duration::from_secs(10).saturating_sub(draining_at.elapsed()))
        .await;
    // Listener completion is separate from the durable metadata acknowledgement.
    if let Err(message) = tokio::task::spawn_blocking(move || observation.flush()).await? {
        eprintln!("{message}");
    }
    Ok(())
}
