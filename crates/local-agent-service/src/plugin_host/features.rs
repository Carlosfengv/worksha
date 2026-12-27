//! Bundled business plugins and ownership of their existing readonly support.
//! HTTP admissions use the same leases as background workers, never UI state.
use local_agent_core::plugin::{
    BuiltinPlugin, CapabilityKey, PluginDescriptor, PluginError, PluginHost, PluginLease,
    PluginResources,
    builtin::{CapabilityKind, CapabilityMetadata, ResourceScope},
};
use std::sync::Arc;

pub(crate) const WORKBENCH: &str = "builtin.workbench";

fn key(id: &'static str) -> CapabilityKey {
    CapabilityKey {
        name: "business.feature",
        version: 1,
        instance: id,
    }
}
pub(crate) struct Feature {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) requires: &'static [&'static str],
    pub(crate) opt_in: bool,
}
impl BuiltinPlugin for Feature {
    fn opt_in(&self) -> bool {
        self.opt_in
    }
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: self.id,
            version: env!("CARGO_PKG_VERSION"),
            provides: vec![key(self.id)],
            requires: self.requires.iter().map(|id| key(id)).collect(),
        }
    }
    fn display_name(&self) -> String {
        self.title.into()
    }
    fn capability_metadata(&self, _: &CapabilityKey) -> CapabilityMetadata {
        CapabilityMetadata {
            kind: CapabilityKind::Command,
            resource_scope: ResourceScope::Application,
        }
    }
    fn prepare(&self) -> Result<PluginResources, PluginError> {
        Ok(PluginResources::default())
    }
}
pub(crate) fn definitions() -> Vec<Arc<dyn BuiltinPlugin>> {
    [
        Feature {
            id: local_agent_core::iam::PLUGIN_ID,
            title: "账号管理",
            requires: &[],
            opt_in: true,
        },
        Feature {
            id: "builtin.providers",
            title: "Providers",
            requires: &[],
            opt_in: false,
        },
        Feature {
            id: "builtin.agents",
            title: "Agents",
            requires: &["builtin.providers"],
            opt_in: false,
        },
        Feature {
            id: "builtin.model-services",
            title: "模型服务",
            requires: &["builtin.providers"],
            opt_in: false,
        },
        Feature {
            id: "builtin.sessions",
            title: "Sessions",
            requires: &[],
            opt_in: false,
        },
        Feature {
            id: "builtin.requests",
            title: "请求",
            requires: &[],
            opt_in: false,
        },
        Feature {
            id: "builtin.overview",
            title: "总览",
            requires: &["builtin.sessions", "builtin.requests"],
            opt_in: false,
        },
        Feature {
            id: WORKBENCH,
            title: "Agent 对话",
            requires: &["builtin.sessions"],
            opt_in: true,
        },
        Feature {
            id: crate::task_memory::PLUGIN,
            title: "项目记忆",
            requires: &["builtin.sessions"],
            opt_in: true,
        },
        Feature {
            id: "builtin.mcp",
            title: "MCP",
            requires: &["builtin.sessions"],
            opt_in: false,
        },
    ]
    .into_iter()
    .map(|feature| Arc::new(feature) as Arc<dyn BuiltinPlugin>)
    .collect()
}
pub(crate) fn owner(plugin: &dyn BuiltinPlugin) -> Option<&'static str> {
    let descriptor = plugin.descriptor();
    if descriptor.id.starts_with("builtin.") {
        return None;
    }
    if let Some(owner) = descriptor
        .requires
        .iter()
        .find(|key| key.name == "business.feature")
    {
        return Some(owner.instance);
    }
    if descriptor.id == crate::projects::LISTENER_ID {
        return Some(crate::projects::PLUGIN_ID);
    }
    if descriptor.id == "activity" {
        return Some("builtin.overview");
    }
    if descriptor.id == "sessions" {
        return Some("builtin.sessions");
    }
    if descriptor
        .provides
        .iter()
        .any(|key| key.name == "agent.client-profile")
    {
        return Some("builtin.agents");
    }
    if descriptor
        .provides
        .iter()
        .any(|key| key.name == "account.source")
    {
        return Some("builtin.providers");
    }
    if descriptor
        .provides
        .iter()
        .any(|key| key.name == "session.source")
    {
        return Some("builtin.sessions");
    }
    None
}
struct Support {
    inner: Arc<dyn BuiltinPlugin>,
    owner: &'static str,
}
pub(crate) fn owned(inner: Arc<dyn BuiltinPlugin>, owner: &'static str) -> Arc<dyn BuiltinPlugin> {
    Arc::new(Support { inner, owner })
}
impl BuiltinPlugin for Support {
    fn opt_in(&self) -> bool {
        self.inner.opt_in()
    }
    fn descriptor(&self) -> PluginDescriptor {
        let mut descriptor = self.inner.descriptor();
        descriptor.requires.push(key(self.owner));
        descriptor
    }
    fn display_name(&self) -> String {
        self.inner.display_name()
    }
    fn optional_requires(&self) -> Vec<CapabilityKey> {
        self.inner.optional_requires()
    }
    fn capability_metadata(&self, key: &CapabilityKey) -> CapabilityMetadata {
        self.inner.capability_metadata(key)
    }
    fn prepare(&self) -> Result<PluginResources, PluginError> {
        self.inner.prepare()
    }
    fn activate(
        &self,
        lease: &PluginLease,
        resources: &mut PluginResources,
    ) -> Result<(), PluginError> {
        self.inner.activate(lease, resources)
    }
    fn health_check(&self) -> Result<(), PluginError> {
        self.inner.health_check()
    }
}
pub(crate) fn register(support: Vec<Arc<dyn BuiltinPlugin>>) -> Vec<Arc<dyn BuiltinPlugin>> {
    let mut factories = definitions();
    factories.extend(crate::projects::plugins());
    factories.extend(
        support
            .into_iter()
            .map(|inner| match owner(inner.as_ref()) {
                Some(owner) => owned(inner, owner),
                None => inner,
            }),
    );
    factories
}
pub(crate) fn active(state: &crate::AppState, id: &'static str) -> bool {
    mounted(&state.readonly.host, id)
}
pub(crate) fn mounted(host: &PluginHost, id: &'static str) -> bool {
    host.acquire(&key(id)).is_ok()
}
