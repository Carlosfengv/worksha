ALTER TABLE platform_meta RENAME TO platform_meta_v2;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=3),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,3,main_store_id FROM platform_meta_v2;
DROP TABLE platform_meta_v2;
CREATE TABLE ext_journal_configs (
    plugin_id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    host_revision TEXT NOT NULL,
    cadence TEXT NOT NULL,
    target_kind TEXT,
    target_id TEXT,
    custom_dir_path TEXT,
    custom_device INTEGER,
    custom_inode INTEGER,
    last_run_at TEXT,
    last_window_end TEXT,
    last_error TEXT,
    updated_at TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE ext_journal_notes (
    plugin_id TEXT NOT NULL,
    note_id TEXT NOT NULL,
    cadence TEXT NOT NULL,
    window_start TEXT NOT NULL,
    window_end TEXT NOT NULL,
    date_key TEXT NOT NULL,
    time_label TEXT NOT NULL,
    title TEXT NOT NULL,
    generator_label TEXT NOT NULL,
    request_count INTEGER NOT NULL DEFAULT 0,
    relative_path TEXT NOT NULL,
    markdown TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (plugin_id, note_id)
) WITHOUT ROWID;
CREATE INDEX idx_ext_journal_notes_order
    ON ext_journal_notes (plugin_id, window_end DESC, created_at DESC);
PRAGMA user_version=3;
