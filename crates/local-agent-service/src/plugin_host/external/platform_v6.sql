ALTER TABLE platform_meta RENAME TO platform_meta_v5;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=6),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,6,main_store_id FROM platform_meta_v5;
DROP TABLE platform_meta_v5;

-- Saving notes or reading sessions never grants permission to read project files.
CREATE TABLE ext_journal_image_directories (
    plugin_id TEXT PRIMARY KEY, digest TEXT NOT NULL, host_revision TEXT NOT NULL,
    dir_path TEXT NOT NULL, device INTEGER NOT NULL, inode INTEGER NOT NULL
) WITHOUT ROWID;
PRAGMA user_version=6;
