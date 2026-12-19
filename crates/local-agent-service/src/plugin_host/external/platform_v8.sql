ALTER TABLE platform_meta RENAME TO platform_meta_v7;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=8),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,8,main_store_id FROM platform_meta_v7;
DROP TABLE platform_meta_v7;

-- The original directory owns the snapshot grant and its revocation boundary.
-- Upgrading never opts an existing directory into additional file access.
CREATE TABLE ext_journal_image_folders (
    plugin_id TEXT NOT NULL REFERENCES ext_journal_image_directories(plugin_id) ON DELETE CASCADE,
    dir_path TEXT NOT NULL,
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL,
    PRIMARY KEY (plugin_id, dir_path)
) WITHOUT ROWID;
PRAGMA user_version=8;
