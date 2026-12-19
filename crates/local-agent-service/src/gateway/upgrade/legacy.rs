use crate::{blocking::StoreReaders, gateway::Gateway};
use local_agent_core::{
    Store, StoreWriter,
    providers::{ConfigError, files},
    routing::Binding,
    runtime::{self, ServiceGuard},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, path::Path};

const RECEIPT: &str = "opencode-upgraded-bindings.json";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    store_id: String,
    bindings: BTreeMap<String, String>,
}

pub(in crate::gateway) struct LegacyOpencode {
    receipt: Receipt,
    store: StoreWriter,
    readers: StoreReaders,
    _desktop: File,
    _service: ServiceGuard,
    _listener: File,
}

impl LegacyOpencode {
    pub(in crate::gateway) fn visit_bindings(&self, mut visit: impl FnMut(&str, &str)) {
        for id in self.receipt.bindings.keys() {
            visit(&self.receipt.store_id, id);
        }
    }
    fn open(directory: &Path, receipt: Receipt) -> Result<Self, ConfigError> {
        let desktop = runtime::lock(directory, "desktop.lock")?;
        let service = ServiceGuard::acquire(directory)?;
        let listener = files::exclusive_lock(&directory.join("gateway/listener.lock"))?;
        if runtime::legacy_store_id(directory)?.as_deref() != Some(&receipt.store_id) {
            return Err(invalid_store());
        }
        // Use the original routing store. Its route versions, tool dispatches
        // and session leases must be read and written together on continuation.
        let store = Store::open(directory).map_err(|_| invalid_store())?;
        if store.database_id()? != receipt.store_id {
            return Err(invalid_store());
        }
        store.budget_recover()?;
        let readers = StoreReaders::new(&store).map_err(|_| invalid_store())?;
        Ok(Self {
            receipt,
            store: StoreWriter::new(store),
            readers,
            _desktop: desktop,
            _service: service,
            _listener: listener,
        })
    }

    pub(in crate::gateway) fn binding_store(
        &self,
        id: &str,
    ) -> Option<(StoreWriter, StoreReaders, String)> {
        let credential = self.receipt.bindings.get(id)?.clone();
        Some((self.store.clone(), self.readers.clone(), credential))
    }
}

pub(super) fn restore(gateway: &Gateway, directory: &Path) -> Result<(), ConfigError> {
    let mut mounted = gateway
        .legacy_opencode
        .lock()
        .map_err(|_| invalid_store())?;
    if mounted.is_some() {
        return Ok(());
    }
    let record = files::read(&gateway.directory.join(RECEIPT))?;
    let Some(bytes) = record.bytes else {
        return Ok(());
    };
    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|_| invalid_store())?;
    if record.stamp.mode != 0o600
        || !canonical_uuid(&receipt.store_id)
        || receipt.bindings.is_empty()
        || receipt.bindings.len() > 500
        || receipt
            .bindings
            .iter()
            .any(|(id, credential)| !canonical_uuid(id) || !canonical_uuid(credential))
    {
        return Err(invalid_store());
    }
    *mounted = Some(LegacyOpencode::open(directory, receipt)?);
    Ok(())
}

pub(super) fn register(
    gateway: &Gateway,
    directory: &Path,
    expected: &Binding,
) -> Result<(), ConfigError> {
    let mut mounted = gateway
        .legacy_opencode
        .lock()
        .map_err(|_| invalid_store())?;
    if mounted.is_none() {
        let store_id = runtime::legacy_store_id(directory)?.ok_or_else(invalid_store)?;
        let receipt = Receipt {
            store_id,
            bindings: BTreeMap::new(),
        };
        *mounted = Some(LegacyOpencode::open(directory, receipt)?);
    }
    let mounted = mounted.as_mut().ok_or_else(invalid_store)?;
    let store = mounted.store.lock().map_err(|_| invalid_store())?;
    let current = store
        .dynamic_binding(&expected.id)?
        .ok_or_else(invalid_store)?;
    if current.agent_id != "opencode"
        || current.scope != expected.scope
        || current.credential_ref != expected.credential_ref
        || current.generation != expected.generation
        || current.target.id != expected.target.id
        || !canonical_uuid(&expected.credential_ref)
    {
        return Err(invalid_store());
    }
    let mut receipt = mounted.receipt.clone();
    if let Some(saved) = receipt.bindings.get(&expected.id) {
        return if saved == &expected.credential_ref {
            Ok(())
        } else {
            Err(invalid_store())
        };
    }
    if receipt.bindings.len() >= 500 {
        return Err(ConfigError::new(
            "capacity",
            "已迁移的 OpenCode 旧绑定已达上限",
        ));
    }
    receipt
        .bindings
        .insert(expected.id.clone(), expected.credential_ref.clone());
    let bytes = serde_json::to_vec(&receipt).map_err(|_| invalid_store())?;
    files::atomic_write(&gateway.directory.join(RECEIPT), &bytes, 0o600)?;
    mounted.receipt = receipt;
    Ok(())
}

fn canonical_uuid(raw: &str) -> bool {
    uuid::Uuid::parse_str(raw).is_ok_and(|id| id.to_string() == raw)
}

fn invalid_store() -> ConfigError {
    ConfigError::new(
        "invalid_upgrade_store",
        "无法核对旧 OpenCode 绑定的数据身份，原数据已保留",
    )
}
