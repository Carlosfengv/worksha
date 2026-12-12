ALTER TABLE platform_meta RENAME TO platform_meta_v4;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=5),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,5,main_store_id FROM platform_meta_v4;
DROP TABLE platform_meta_v4;

-- Pre-v5 notes have totals only. Never use today's sources to fill in old reports.
ALTER TABLE ext_journal_notes ADD COLUMN insights TEXT;
PRAGMA user_version=5;
