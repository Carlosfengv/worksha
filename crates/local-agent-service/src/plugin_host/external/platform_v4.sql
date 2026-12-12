ALTER TABLE platform_meta RENAME TO platform_meta_v3;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=4),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,4,main_store_id FROM platform_meta_v3;
DROP TABLE platform_meta_v3;

-- A v3 preference save could accidentally renew a directory. Never import that authority.
ALTER TABLE ext_journal_configs ADD COLUMN needs_directory INTEGER NOT NULL DEFAULT 0;
UPDATE ext_journal_configs SET needs_directory = 1 WHERE custom_dir_path IS NOT NULL;
ALTER TABLE ext_journal_configs DROP COLUMN custom_dir_path;
ALTER TABLE ext_journal_configs DROP COLUMN custom_device;
ALTER TABLE ext_journal_configs DROP COLUMN custom_inode;
ALTER TABLE ext_journal_notes ADD COLUMN session_count INTEGER;
CREATE TABLE ext_journal_directories (
    plugin_id TEXT PRIMARY KEY, digest TEXT NOT NULL, host_revision TEXT NOT NULL,
    dir_path TEXT NOT NULL, device INTEGER NOT NULL, inode INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE ext_deliverable_directories (
    plugin_id TEXT PRIMARY KEY, digest TEXT NOT NULL, host_revision TEXT NOT NULL,
    dir_path TEXT NOT NULL, device INTEGER NOT NULL, inode INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE ext_journal_consents (
    plugin_id TEXT PRIMARY KEY, digest TEXT NOT NULL, host_revision TEXT NOT NULL,
    target_hash TEXT NOT NULL, excerpts INTEGER NOT NULL, diagnostics INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE ext_journal_runs (
    plugin_id TEXT NOT NULL, note_id TEXT NOT NULL, stage TEXT NOT NULL,
    window_end TEXT NOT NULL, relative_path TEXT, PRIMARY KEY(plugin_id, note_id)
) WITHOUT ROWID;
PRAGMA user_version=4;
