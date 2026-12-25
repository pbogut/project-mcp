CREATE TABLE document_revisions (
    remote_url TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL,
    key TEXT NOT NULL, revision INTEGER NOT NULL,
    overview TEXT, details TEXT,
    PRIMARY KEY (remote_url, branch, name, key, revision),
    CHECK ((key = '') = (overview IS NULL) AND (overview IS NULL) = (details IS NULL))
);

-- Removing the last root archives the task, even in an older running server.
-- The empty key marks the end of the task. Its revision exceeds every old
-- document revision, invalidating even pending first writes to unseen keys.
CREATE TRIGGER archive_documents AFTER DELETE ON plan_worktrees
WHEN NOT EXISTS (
    SELECT 1 FROM plan_worktrees
    WHERE remote_url=OLD.remote_url AND branch=OLD.branch AND name=OLD.name
) BEGIN
    INSERT INTO document_revisions (remote_url, branch, name, key, revision)
    SELECT OLD.remote_url, OLD.branch, OLD.name, '', coalesce(max(revision), 0) + 1
    FROM document_revisions
    WHERE remote_url=OLD.remote_url AND branch=OLD.branch AND name=OLD.name;
END;
