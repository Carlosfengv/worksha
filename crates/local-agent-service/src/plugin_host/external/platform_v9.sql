ALTER TABLE platform_meta RENAME TO platform_meta_v8;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=9),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,9,main_store_id FROM platform_meta_v8;
DROP TABLE platform_meta_v8;

-- Preserve the single schedule (including manual-only) and its watermark.
-- Keep disabled watermarks so toggling a period cannot re-send a closed window.
CREATE TABLE ext_journal_schedules (
    plugin_id TEXT NOT NULL REFERENCES ext_journal_configs(plugin_id) ON DELETE CASCADE,
    cadence TEXT NOT NULL CHECK (cadence IN ('1h','2h','4h','daily','weekly','monthly')),
    enabled INTEGER NOT NULL CHECK (enabled IN (0,1)),
    enabled_at TEXT NOT NULL,
    last_window_end TEXT,
    retry_at TEXT,
    PRIMARY KEY (plugin_id, cadence)
) WITHOUT ROWID;
INSERT INTO ext_journal_schedules(plugin_id,cadence,enabled,enabled_at,last_window_end)
    SELECT plugin_id,cadence,1,updated_at,last_window_end FROM ext_journal_configs
    WHERE cadence IN ('1h','2h','4h','daily','weekly');
PRAGMA user_version=9;
