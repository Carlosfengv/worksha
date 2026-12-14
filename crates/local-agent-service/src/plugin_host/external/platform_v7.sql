ALTER TABLE platform_meta RENAME TO platform_meta_v6;
CREATE TABLE platform_meta (
    id INTEGER PRIMARY KEY CHECK (id=1),
    schema_version INTEGER NOT NULL CHECK (schema_version=7),
    main_store_id TEXT NOT NULL
);
INSERT INTO platform_meta SELECT id,7,main_store_id FROM platform_meta_v6;
DROP TABLE platform_meta_v6;

-- Existing image grants allowed live previews only. Never upgrade them silently.
ALTER TABLE ext_journal_image_directories
    ADD COLUMN save_snapshots INTEGER NOT NULL DEFAULT 0 CHECK (save_snapshots IN (0,1));
CREATE TABLE ext_journal_snapshots (
    plugin_id TEXT NOT NULL,
    note_id TEXT NOT NULL,
    access_hash TEXT NOT NULL,
    pictures BLOB NOT NULL CHECK(length(pictures) <= 4259840),
    PRIMARY KEY (plugin_id,note_id),
    FOREIGN KEY (plugin_id,note_id) REFERENCES ext_journal_notes(plugin_id,note_id) ON DELETE CASCADE,
    FOREIGN KEY (plugin_id) REFERENCES ext_journal_image_directories(plugin_id) ON DELETE CASCADE
);
PRAGMA user_version=7;
