use std::collections::{BTreeMap, BTreeSet};

use local_agent_core::plugin::{
    external::{Manifest, Runtime},
    platform::*,
};

use super::{Checked, Result, fail, package};

pub(super) fn opted_in(manifest: &Manifest) -> bool {
    manifest
        .capabilities
        .iter()
        .any(|capability| capability == CAPABILITY)
}

pub(super) fn parse(
    manifest: &Manifest,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Option<PlatformDefinition>> {
    if !opted_in(manifest) {
        if manifest.capabilities.iter().any(|capability| {
            [
                STORAGE,
                DIRECTORY_SOURCE,
                PROVIDER_ADAPTER,
                ACTIVITY_JOURNAL,
                DELIVERABLES,
                SKILLS,
            ]
            .contains(&capability.as_str())
        }) {
            return Err(fail("permission_denied"));
        }
        return Ok(None);
    }
    let bytes = files.get("platform.json").ok_or(fail("invalid_input"))?;
    if bytes.len() > MAX_DECLARATION_BYTES {
        return Err(fail("resource_limit"));
    }
    let definition: PlatformDefinition = serde_json::from_slice(bytes).checked("invalid_input")?;
    validate(manifest, &definition)?;
    Ok(Some(definition))
}

fn title(value: &str) -> bool {
    !value.is_empty() && value.len() <= 120 && !value.chars().any(char::is_control)
}

fn validate(manifest: &Manifest, definition: &PlatformDefinition) -> Result<()> {
    if definition.schema_version != 1 {
        return Err(fail("incompatible_api"));
    }
    let directory = manifest
        .capabilities
        .iter()
        .any(|capability| capability == DIRECTORY_SOURCE);
    let provider = manifest
        .capabilities
        .iter()
        .any(|capability| capability == PROVIDER_ADAPTER);
    let journal = manifest
        .capabilities
        .iter()
        .any(|capability| capability == ACTIVITY_JOURNAL);
    let deliverables = manifest
        .capabilities
        .iter()
        .any(|capability| capability == DELIVERABLES);
    let skills = manifest
        .capabilities
        .iter()
        .any(|capability| capability == SKILLS);
    if skills != definition.skills.is_some() {
        return Err(fail("permission_denied"));
    }
    if let Some(def) = &definition.skills {
        if def.quality != manifest.requires.iter().any(|r| r == SKILL_QUALITY)
            || def.task_outcomes != manifest.requires.iter().any(|r| r == SKILL_OUTCOMES)
            || def.insights != manifest.requires.iter().any(|r| r == SKILL_INSIGHTS)
        {
            return Err(fail("permission_denied"));
        }
        if def.include_writes
            != manifest
                .permissions
                .contains(&local_agent_core::plugin::external::Permission::DeliverablesRead)
        {
            return Err(fail("permission_denied"));
        }
        if ![0, 1, 7, 30].contains(&def.default_days)
            || definition.views.is_empty()
            || definition
                .views
                .values()
                .any(|v| v.kind != ViewKind::SkillExplorer)
            || definition.slots.is_empty()
            || definition
                .slots
                .iter()
                .any(|s| s.point != SlotPoint::NavHomeSidebar)
            || definition.log_sink.is_some()
            || !definition.collections.is_empty()
            || definition.wasm.is_some()
        {
            return Err(fail("invalid_input"));
        }
    }
    if directory != matches!(definition.adapter, Some(AdapterDef::AgentAdapter { .. }))
        || provider != matches!(definition.adapter, Some(AdapterDef::ProviderAdapter))
        || journal != definition.journal.is_some()
        || deliverables != definition.deliverables.is_some()
    {
        return Err(fail("permission_denied"));
    }
    if let Some(deliv_def) = &definition.deliverables
        && ![0, 1, 7, 30].contains(&deliv_def.default_days)
    {
        return Err(fail("invalid_input"));
    }
    // A document renderer cannot also be a source, sink, storage client or action.
    if let Some(wasm) = definition.wasm.as_ref().filter(|w| w.journal_document)
        && (!journal
            || manifest.capabilities.len() != 2
            || manifest.permissions.len() != 1
            || wasm.render
            || wasm.action
            || definition.log_sink.is_some()
            || !definition.collections.is_empty()
            || !definition
                .views
                .values()
                .any(|v| v.kind == ViewKind::MarkdownTree))
    {
        return Err(fail("permission_denied"));
    }
    if let Some(journal_def) = &definition.journal {
        if journal_def.cadences.len() > 7
            || journal_def
                .default_schedules
                .as_ref()
                .is_some_and(|defaults| {
                    !journal_def.valid_schedules(journal_def.default_cadence, defaults)
                        || !journal_def.cadences.contains(&JournalCadence::Manual)
                })
            || (journal_def.default_schedules.is_none()
                && (journal_def.default_cadence == JournalCadence::Monthly
                    || journal_def.cadences.contains(&JournalCadence::Monthly)))
            || journal_def.cadences.iter().collect::<BTreeSet<_>>().len()
                != journal_def.cadences.len()
            || (!journal_def.cadences.is_empty()
                && !journal_def.cadences.contains(&journal_def.default_cadence))
        {
            return Err(fail("invalid_input"));
        }
        let invalid_prompt = |prompt: &String, limit| {
            prompt.trim().is_empty()
                || prompt.len() > limit
                || prompt
                    .chars()
                    .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
        };
        if journal_def
            .prompt_template
            .as_ref()
            .is_some_and(|p| invalid_prompt(p, 4096))
            || journal_def.period_prompts.as_ref().is_some_and(|p| {
                journal_def.prompt_template.is_none()
                    || [&p.hourly, &p.daily, &p.weekly, &p.monthly]
                        .into_iter()
                        .any(|text| invalid_prompt(text, 1536))
            })
        {
            return Err(fail("invalid_input"));
        }
    }
    if let Some(AdapterDef::AgentAdapter { source_mapper }) = &definition.adapter {
        super::platform::validate_mapper(source_mapper)?;
    }
    if definition.collections.len() > 16
        || definition.views.len() > 24
        || definition.slots.len() > 32
    {
        return Err(fail("resource_limit"));
    }
    if !definition.collections.is_empty()
        && !manifest
            .capabilities
            .iter()
            .any(|capability| capability == STORAGE)
    {
        return Err(fail("permission_denied"));
    }
    for (id, collection) in &definition.collections {
        if !package::local_id(id) || collection.fields.is_empty() || collection.fields.len() > 32 {
            return Err(fail("invalid_input"));
        }
        for (id, field) in &collection.fields {
            if !package::local_id(id)
                || !title(&field.label)
                || (field.kind == FieldKind::Enum) == field.options.is_empty()
                || field.options.len() > 32
                || field.options.iter().any(|option| !title(option))
                || field.options.iter().collect::<BTreeSet<_>>().len() != field.options.len()
            {
                return Err(fail("invalid_input"));
            }
        }
        if collection.group_by.as_ref().is_some_and(|key| {
            !collection
                .fields
                .get(key)
                .is_some_and(|field| field.kind == FieldKind::Enum && field.required)
        }) {
            return Err(fail("invalid_input"));
        }
    }
    for (id, view) in &definition.views {
        let collection = view
            .collection
            .as_ref()
            .and_then(|key| definition.collections.get(key));
        if !package::local_id(id)
            || !title(&view.title)
            || (view.collection.is_some() && collection.is_none())
            || (view.kind == ViewKind::Kanban
                && collection.is_none_or(|item| item.group_by.is_none()))
            || (view.kind == ViewKind::MarkdownTree
                && (definition.journal.is_none()
                    || view.collection.is_some()
                    || !view.actions.is_empty()))
            || (view.kind == ViewKind::DeliverablesExplorer
                && (definition.deliverables.is_none()
                    || view.collection.is_some()
                    || !view.actions.is_empty()))
            || (view.kind == ViewKind::SkillExplorer
                && (!skills || view.collection.is_some() || !view.actions.is_empty()))
            || view
                .primary_field
                .as_ref()
                .is_some_and(|key| collection.is_none_or(|item| !item.fields.contains_key(key)))
            || view.actions.len() > 5
            || view.actions.iter().any(|action| match action {
                PlatformAction::SetValue => !manifest
                    .capabilities
                    .iter()
                    .any(|capability| capability == STORAGE),
                _ => collection.is_none(),
            })
        {
            return Err(fail("invalid_input"));
        }
    }
    let mut ids = BTreeSet::new();
    for slot in &definition.slots {
        let view = definition
            .views
            .get(&slot.view_id)
            .ok_or(fail("invalid_input"))?;
        let reference_target = slot.filter_by_context.as_ref().map(|field| {
            view.collection
                .as_ref()
                .and_then(|key| definition.collections.get(key))
                .and_then(|collection| collection.fields.get(field))
                .and_then(|field| field.kind.reference())
        });
        if !package::local_id(&slot.id)
            || definition.views.contains_key(&slot.id)
            || !ids.insert(&slot.id)
            || (slot.point != SlotPoint::NavHomeSidebar
                && (slot.group.is_some() || slot.icon.is_some()))
            || slot
                .icon
                .as_ref()
                .is_some_and(|icon| !package::local_id(icon))
            || reference_target
                .is_some_and(|target| target.is_none() || target != slot.point.target())
            || (is_actions(slot.point) && view.kind != ViewKind::ActionBar)
        {
            return Err(fail("invalid_input"));
        }
    }
    if definition
        .log_sink
        .as_ref()
        .is_some_and(|sink| matches!(sink.format, LogFormat::Wasm))
        && !matches!(manifest.runtime, Runtime::WasmComponent { .. })
    {
        return Err(fail("invalid_input"));
    }
    if definition.wasm.is_some() && !matches!(manifest.runtime, Runtime::WasmComponent { .. }) {
        return Err(fail("invalid_input"));
    }
    Ok(())
}

fn is_actions(point: SlotPoint) -> bool {
    matches!(
        point,
        SlotPoint::SessionsToolbarActions
            | SlotPoint::RequestsToolbarActions
            | SlotPoint::SessionDetailActions
            | SlotPoint::ProjectDetailActions
            | SlotPoint::RequestDetailActions
            | SlotPoint::AgentDetailActions
            | SlotPoint::ProviderDetailActions
            | SlotPoint::AccountDetailActions
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn platform_schemas_match_committed_artifacts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../contracts/plugins/platform");
        for (name, schema) in local_agent_core::plugin::platform::schemas()
            .as_object()
            .unwrap()
        {
            let committed: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join(format!("{name}.schema.json"))).unwrap(),
            )
            .unwrap();
            assert_eq!(&committed, schema);
        }
    }
}
