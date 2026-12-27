ALTER TABLE platform_meta RENAME TO platform_meta_v9;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=10),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,10,main_store_id FROM platform_meta_v9;
DROP TABLE platform_meta_v9;

-- Existing grants keep their strict device + inode check until verified.
ALTER TABLE ext_journal_image_directories ADD COLUMN file_identity TEXT;
ALTER TABLE ext_journal_image_folders ADD COLUMN file_identity TEXT;
PRAGMA user_version=10;
