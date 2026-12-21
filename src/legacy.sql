-- An older server may still have the database open. Its queries have no
-- name predicate, so expose only the original branch plan under the old names.
CREATE VIEW revisions AS
SELECT remote_url AS remote, branch, revision, overview, details, archived_at
FROM plan_revisions WHERE name = 'default';

CREATE VIEW worktrees AS
SELECT remote_url AS remote, branch, root
FROM plan_worktrees WHERE name = 'default';

CREATE TRIGGER legacy_save INSTEAD OF INSERT ON revisions BEGIN
    INSERT INTO plan_revisions (remote_url, branch, name, revision, overview, details, archived_at)
    VALUES (NEW.remote, NEW.branch, 'default', NEW.revision, NEW.overview, NEW.details, NEW.archived_at);
    DELETE FROM selections
    WHERE NEW.archived_at IS NOT NULL AND remote_url = NEW.remote AND branch = NEW.branch AND name = 'default';
END;

CREATE TRIGGER legacy_remember INSTEAD OF INSERT ON worktrees BEGIN
    INSERT OR IGNORE INTO plan_worktrees (remote_url, branch, name, root)
    VALUES (NEW.remote, NEW.branch, 'default', NEW.root);
END;

CREATE TRIGGER legacy_forget INSTEAD OF DELETE ON worktrees BEGIN
    DELETE FROM plan_worktrees
    WHERE remote_url = OLD.remote AND branch = OLD.branch AND name = 'default' AND root = OLD.root;
END;
