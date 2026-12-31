use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};

fn git(path: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn repo(state: &Path, name: &str) -> PathBuf {
    let path = state.join(name);
    git(state, &["init", "-qb", "feature/checkout", name]);
    git(
        &path,
        &["remote", "add", "origin", "git@example.test:shop.git"],
    );
    path
}

fn command(state: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_project-mcp"));
    command.env("XDG_STATE_HOME", state);
    command
}

fn commit(path: &Path, message: &str) {
    git(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            message,
        ],
    );
}

struct Client {
    process: Child,
    output: BufReader<ChildStdout>,
    session: Option<&'static str>,
}

impl Client {
    fn start(state: &Path, dir: &Path) -> Self {
        let mut process = command(state)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        let mut client = Self {
            process,
            output,
            session: None,
        };
        let result = client.request("server/discover", json!({}));
        assert!(
            result["instructions"]
                .as_str()
                .unwrap()
                .contains("Plan mode")
        );
        client
    }

    fn request(&mut self, method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        if let Some(session) = self.session {
            params["_meta"]["ai.opencode/sessionID"] = json!(session);
        }
        let msg = json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params});
        writeln!(self.process.stdin.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert!(response["error"].is_null(), "{response}");
        response["result"].clone()
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name":name, "arguments":args}))
    }

    fn read(&mut self) -> Value {
        self.content("plan_read", json!({}))
    }

    fn content(&mut self, name: &str, args: Value) -> Value {
        let result = self.call(name, args);
        assert_eq!(result["isError"], false, "{result}");
        result["structuredContent"].clone()
    }

    fn save(&mut self, overview: &str, details: &str) -> Value {
        let mut plan = self.read();
        plan["overview"] = json!(overview);
        plan["details"] = json!(details);
        self.content("plan_update", plan)
    }

    fn select(&mut self, name: &str) -> Value {
        self.content("plan_select", json!({"name":name}))
    }

    fn document(&mut self, key: &str) -> Value {
        self.content("document_read", json!({"key":key, "details":true}))
    }

    fn save_document(&mut self, key: &str, overview: &str, details: &str) -> Value {
        let mut doc = self.document(key);
        doc["overview"] = json!(overview);
        doc["details"] = json!(details);
        self.content("document_update", doc)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.process.stdin.take();
        self.process.wait().unwrap();
    }
}

const REPORT: &str = "implementation-report";

#[test]
fn cli_config_shares_json_with_mcp_and_guards_panel_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let cli = |args: &[&str]| {
        command(tmp.path())
            .current_dir(&dir)
            .arg("config")
            .args(args)
            .output()
            .unwrap()
    };
    let read = |args: &[&str]| -> Value {
        let out = cli(args);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(read(&[]), json!({}));
    let mut mcp = Client::start(tmp.path(), &dir);
    mcp.content("config_set", json!({"key":"a.b", "value":null}));
    for (key, text, expected) in [
        ("a", "plain text", json!("plain text")),
        ("b", "\"false\"", json!("false")),
        ("c", "-42", json!(-42)),
        ("d", r#"{"x":[1, true]}"#, json!({"x":[1,true]})),
    ] {
        assert!(cli(&["set", key, text]).status.success());
        assert_eq!(
            mcp.content("config_get", json!({"key":key}))["value"],
            expected
        );
    }
    assert_eq!(
        read(&[]),
        json!({"a":"plain text","a.b":null,"b":"false","c":-42,"d":{"x":[1,true]}})
    );
    for args in [&["set", "a", "{"][..], &["set", "a"], &["unset", " bad"]] {
        assert!(!cli(args).status.success());
    }
    let snapshot = read(&["--entries"]);
    assert_eq!(
        snapshot["entries"][0],
        json!({"key":"a", "json":"\"plain text\""})
    );
    let origin = format!("--origin={}", snapshot["remote"].as_str().unwrap());
    let mut child = command(tmp.path())
        .current_dir(&dir)
        .args([
            "config",
            &origin,
            "set",
            "--stdin",
            "--",
            "-key with spaces",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let number = "184467440737095516161";
    child
        .stdin
        .take()
        .unwrap()
        .write_all(number.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(read(&["--entries"])["entries"][0]["json"], number);
    assert!(
        cli(&[&origin, "unset", "--", "-key with spaces"])
            .status
            .success()
    );
    assert_eq!(read(&["--entries"]), snapshot);
    git(
        &dir,
        &["remote", "set-url", "origin", "git@example.test:other.git"],
    );
    assert!(!cli(&[&origin, "set", "a", "other"]).status.success());
    assert!(!cli(&[&origin, "unset", "a"]).status.success());
    assert_eq!(read(&[]), json!({}));
}

#[test]
fn settings_follow_origin_across_worktrees_and_clones_without_selecting_a_task() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    git(&dir, &["switch", "-c", "main"]);
    commit(&dir, "Initial");
    git(&dir, &["worktree", "add", "-qb", "feature/tax", "../tax"]);
    let mut main = Client::start(state, &dir);
    let mut tax = Client::start(state, &state.join("tax"));
    let key = json!({"key":"a.b"});
    let first = json!({"key":"a.b","value":"first"});
    assert_eq!(main.content("config_get", key.clone()), key);
    assert_eq!(main.content("config_set", first.clone()), first);
    assert_eq!(main.content("plan_list", json!({}))["plans"], json!([]));
    assert_eq!(tax.content("config_get", key.clone()), first);
    let plan = tax.save("Tax", "notes");
    tax.content(
        "plan_archive",
        json!({"remote":plan["remote"], "branch":plan["branch"], "revision":plan["revision"]}),
    );
    git(&state.join("tax"), &["switch", "--detach"]);
    assert_eq!(tax.content("config_get", key.clone()), first);
    let second = json!({"key":"a.b","value":"second"});
    tax.content("config_set", second.clone());
    assert_eq!(main.content("config_get", key.clone()), second);
    drop(main);
    drop(tax);

    let other = repo(state, "clone");
    let mut clone = Client::start(state, &other);
    assert_eq!(clone.content("config_get", key.clone()), second);
    git(
        &other,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.test/shop.git",
        ],
    );
    assert_eq!(clone.content("config_get", key.clone()), key);
    clone.content("config_set", first.clone());
    let mut main = Client::start(state, &dir);
    assert_eq!(main.content("config_unset", key.clone()), key);
    assert_eq!(main.content("config_unset", key.clone()), key);
    assert_eq!(main.content("config_get", key.clone()), key);
    assert_eq!(clone.content("config_get", key), first);
}

#[test]
fn settings_preserve_json_types_and_reject_invalid_keys_and_unsafe_origins() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    let nested = json!({"key":"a","value":{"b":["x", 2, null], "c":true}});
    client.content("config_set", nested.clone());
    let numbers = "[0.9999999999999999,184467440737095516161]";
    client.content(
        "config_set",
        json!({"key":"numbers","value":serde_json::from_str::<Value>(numbers).unwrap()}),
    );
    assert_eq!(
        client.content("config_get", json!({"key":"numbers"}))["value"].to_string(),
        numbers
    );
    for value in [json!(false), json!(0), json!(""), json!([]), Value::Null] {
        let expected = json!({"key":"a.b", "value":value});
        assert_eq!(client.content("config_set", expected.clone()), expected);
        assert_eq!(client.content("config_get", json!({"key":"a.b"})), expected);
    }
    client.content("config_unset", json!({"key":"a.b"}));
    assert_eq!(client.content("config_get", json!({"key":"a"})), nested);
    for key in ["", " bad", "bad\nkey", &"x".repeat(129)] {
        assert_eq!(
            client.call("config_set", json!({"key":key, "value":1}))["isError"],
            true
        );
    }
    for url in [
        "https://token@example.test/shop.git",
        "https://example.test/shop?token=x",
    ] {
        git(&dir, &["remote", "set-url", "origin", url]);
        for tool in ["config_get", "config_unset", "config_set"] {
            let mut input = json!({"key":"a"});
            if tool == "config_set" {
                input["value"] = json!(1);
            }
            let error = client.call(tool, input);
            assert_eq!(error["isError"], true);
            assert!(!error.to_string().contains(url));
        }
    }
}

#[test]
fn first_start_copies_document_history_and_selections_including_the_wal() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    git(&dir, &["switch", "-c", "master"]);
    let mut client = Client::start(state, &dir);
    client.session = Some("ses_old");
    client.select("shipping");
    client.save("Ship", "Plan notes");
    client.save_document(REPORT, "First", "original");
    client.save_document(REPORT, "Second", "updated");
    drop(client);

    let old = state.join("document-mcp/documents.db");
    std::fs::create_dir(old.parent().unwrap()).unwrap();
    std::fs::rename(state.join("project-mcp/project.db"), &old).unwrap();
    let legacy = rusqlite::Connection::open(&old).unwrap();
    legacy
        .execute_batch(
            "DROP TABLE IF EXISTS project_config;
             PRAGMA user_version=3;
             PRAGMA wal_checkpoint(TRUNCATE);
             UPDATE plan_revisions SET overview='In WAL';",
        )
        .unwrap();
    assert!(old.with_extension("db-wal").metadata().unwrap().len() > 0);

    let start = || {
        let mut client = Client::start(state, &dir);
        client.session = Some("ses_old");
        assert_eq!(client.read()["overview"], "In WAL");
        client
    };
    let mut a = std::thread::scope(|s| {
        let b = s.spawn(start);
        let a = start();
        assert_eq!(b.join().unwrap().document(REPORT)["details"], "updated");
        a
    });
    let first = a.content(
        "document_read",
        json!({"key":REPORT, "revision":1, "details":true}),
    );
    assert_eq!(first["details"], "original");
    a.content("config_set", json!({"key":"a.b", "value":"first"}));
    a.save("New database", "New notes");
    drop(a);
    let mut restarted = Client::start(state, &dir);
    restarted.session = Some("ses_old");
    assert_eq!(restarted.read()["overview"], "New database");
    assert_eq!(
        legacy
            .query_row("SELECT count(*) FROM plan_revisions", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn failed_migration_does_not_leave_an_empty_project_database() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    std::fs::create_dir(state.join("document-mcp")).unwrap();
    std::fs::write(state.join("document-mcp/documents.db"), b"invalid database").unwrap();
    let result = command(state).arg("archive-missing").output().unwrap();
    assert!(!result.status.success());
    assert!(!state.join("project-mcp/project.db").exists());
}

#[test]
fn report_without_a_plan_survives_restart_and_presents_an_exact_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "master"]);
    let mut a = Client::start(tmp.path(), &dir);
    a.session = Some("ses_a");
    assert_eq!(
        a.call("document_read", json!({"key": REPORT}))["isError"],
        true
    );
    let blank = a.select("shipping");
    let initial = a.document(REPORT);
    assert_eq!(initial["name"], "shipping");
    assert_eq!(initial["overview"], Value::Null);
    assert_eq!(initial["revision"], 0);
    let open = "## Issues\n- Tracking bypassed the driver.";
    let saved = a.save_document(REPORT, "One deviation", open);
    assert_eq!(saved["revision"], 1);
    assert!(saved.get("details").is_none());
    assert_eq!(a.read(), blank);
    assert_eq!(a.content("plan_list", json!({}))["plans"], json!([blank]));
    drop(a);

    let output = command(tmp.path())
        .current_dir(&dir)
        .args(["read", "--session-id", "ses_a", "--documents"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let restored: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(restored["name"], "shipping");
    assert_eq!(restored["overview"], Value::Null);
    assert_eq!(
        restored["documents"],
        json!([
            {"key":REPORT, "revision":1, "overview":"One deviation"}
        ])
    );

    let mut b = Client::start(tmp.path(), &dir);
    b.session = Some("ses_a");
    let mut stale = b.document(REPORT);
    assert_eq!(stale["details"], open);
    let closed = "## Issues\n- Tracking bypassed the driver. Fixed and tested.";
    assert_eq!(b.save_document(REPORT, "Fixed", closed)["revision"], 2);
    stale["details"] = json!("lost edit");
    assert_eq!(b.call("document_update", stale)["isError"], true);
    assert_eq!(b.document(REPORT)["details"], closed);
    let pinned = b.content(
        "document_read",
        json!({"key":REPORT,"revision":1,"details":true}),
    );
    assert_eq!(pinned["details"], open);
    assert_eq!(
        b.call("document_read", json!({"key":REPORT,"revision":3}))["isError"],
        true
    );
    assert_eq!(b.save_document("research", "API", "notes")["revision"], 1);
    let index = b.content("document_list", json!({}));
    assert_eq!(
        index["documents"],
        json!([
            {"key":REPORT,"revision":2,"overview":"Fixed"},
            {"key":"research","revision":1,"overview":"API"}
        ])
    );
    assert_eq!(b.save("Ship", "Plan notes")["revision"], 1);
    assert_eq!(b.content("document_list", json!({})), index);
    b.select("receipts");
    assert_eq!(
        b.content("document_list", json!({"name":"shipping"})),
        index
    );
    let inspected = b.content(
        "document_read",
        json!({"name":"shipping","key":REPORT,"details":true}),
    );
    assert_eq!(inspected["details"], closed);
    assert_eq!(b.document(REPORT)["revision"], 0);
    assert_eq!(b.call("document_update", inspected)["isError"], true);
}

#[test]
fn decisions_are_append_only_and_scoped_to_the_selected_task() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let mut client = Client::start(tmp.path(), &dir);
    client.session = Some("ses_a");
    let first = json!({"details":"## Routing\nUse the courier."});
    assert_eq!(
        client.call("decisions_append", first.clone())["isError"],
        true
    );
    let plan = client.select("shipping");
    let empty = client.content("decisions_read", json!({}));
    assert_eq!(empty["revision"], 0);
    assert!(empty["overview"].is_null());
    assert_eq!(
        client.call("decisions_append", json!({"details":" \n"}))["isError"],
        true
    );
    assert_eq!(client.content("plan_list", json!({}))["plans"], json!([]));

    let saved = client.content("decisions_append", first.clone());
    assert_eq!(saved["name"], "shipping");
    assert_eq!(saved["key"], "decisions");
    assert_eq!(saved["revision"], 1);
    assert!(saved.get("details").is_none());
    assert_eq!(
        client.content("decisions_read", json!({"details":false})),
        saved
    );
    assert_eq!(client.read(), plan);
    let mut replacement = saved;
    replacement["details"] = json!("Overwrite");
    for tool in ["document_update", "document_append"] {
        assert_eq!(client.call(tool, replacement.clone())["isError"], true);
    }
    assert_eq!(
        client.call("document_read", json!({"key":"decisions"}))["isError"],
        true
    );
    client.content(
        "decisions_append",
        json!({"details":"Correction: use pickup."}),
    );
    let log = client.content("decisions_read", json!({}));
    assert_eq!(log["revision"], 2);
    assert_eq!(
        log["details"],
        "## Routing\nUse the courier.\n\nCorrection: use pickup."
    );
    client.select("tax");
    let old = client.content("decisions_read", json!({"name":"shipping","revision":1}));
    assert_eq!(old["details"], first["details"]);
    let wrong = json!({"name":"shipping","details":"Wrong task"});
    assert_eq!(client.call("decisions_append", wrong)["isError"], true);
    assert!(client.content("decisions_read", json!({}))["overview"].is_null());
}

#[test]
fn concurrent_decisions_create_one_log_and_keep_both_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut a = Client::start(tmp.path(), &dir);
    let mut b = Client::start(tmp.path(), &dir);
    let (left, right) = std::thread::scope(|s| {
        let left = s.spawn(|| a.content("decisions_append", json!({"details":"Left"})));
        let right = b.content("decisions_append", json!({"details":"Right"}));
        (left.join().unwrap(), right)
    });
    assert_ne!(left["revision"], right["revision"]);
    let saved = a.content("decisions_read", json!({}));
    assert_eq!(saved["revision"], 2);
    let expected = if left["revision"] == 1 {
        "Left\n\nRight"
    } else {
        "Right\n\nLeft"
    };
    assert_eq!(saved["details"], expected);
}

#[test]
fn decisions_keep_existing_history_and_respect_archive_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    // Simulate a document saved before the key became reserved.
    client.save_document("old", "Shipping choices", "Original");
    rusqlite::Connection::open(tmp.path().join("project-mcp/project.db"))
        .unwrap()
        .execute(
            "UPDATE document_revisions SET key='decisions' WHERE key='old'",
            [],
        )
        .unwrap();
    let stale = json!({"revision":1,"details":"Late"});
    client.content("decisions_append", json!({"details":"New"}));
    let saved = client.content("decisions_read", json!({}));
    assert_eq!(saved["details"], "Original\n\nNew");
    assert_eq!(saved["overview"], "Shipping choices");
    let mut target = client.read();
    target.as_object_mut().unwrap().remove("overview");
    target["documents"] = json!({"decisions":1});
    assert_eq!(client.call("plan_archive", target.clone())["isError"], true);
    target["documents"] = json!({"decisions":2});
    client.content("plan_archive", target);
    let empty = client.content("decisions_read", json!({}));
    assert!(empty["overview"].is_null());
    assert_eq!(
        client.call("decisions_read", json!({"revision":1}))["isError"],
        true
    );
    let entry = json!({"revision":empty["revision"],"details":"Fresh"});
    client.content("decisions_append", entry);
    assert_eq!(client.call("decisions_append", stale)["isError"], true);
    assert_eq!(
        client.content("decisions_read", json!({}))["details"],
        "Fresh"
    );
}

#[test]
fn append_records_only_new_markdown_and_keeps_previous_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let mut a = Client::start(tmp.path(), &dir);
    a.session = Some("ses_a");
    let first = json!({"key":REPORT,"overview":"Decisions","details":"## Start  \n"});
    assert_eq!(a.call("document_append", first.clone())["isError"], true);
    let plan = a.select("shipping");
    let saved = a.content("document_append", first);
    assert_eq!(saved["name"], "shipping");
    assert_eq!(saved["revision"], 1);
    assert!(saved.get("details").is_none());
    assert_eq!(a.read(), plan);
    assert_eq!(a.content("plan_list", json!({}))["plans"], json!([plan]));

    let second = a.content("document_append", json!({"key":REPORT,"details":"- Tax"}));
    assert_eq!(second["revision"], 2);
    assert_eq!(second["overview"], "Decisions");
    assert!(second.get("details").is_none());
    assert_eq!(a.document(REPORT)["details"], "## Start  \n\n- Tax");
    let pinned = a.content(
        "document_read",
        json!({"key":REPORT,"revision":1,"details":true}),
    );
    assert_eq!(pinned["details"], "## Start  \n");
    assert_eq!(a.call("document_update", pinned)["isError"], true);
    let entry = "\r\n\r\n## Next\n";
    a.content("document_append", json!({"key":REPORT,"details":entry}));
    assert_eq!(
        a.document(REPORT)["details"],
        "## Start  \n\n- Tax\r\n\r\n## Next\n"
    );
}

#[test]
fn concurrent_appends_keep_both_entries_and_the_original_overview() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut a = Client::start(tmp.path(), &dir);
    let mut b = Client::start(tmp.path(), &dir);
    let mut left = a.save_document(REPORT, "Decisions", "First\n\n");
    let mut right = left.clone();
    left["details"] = json!("Left");
    right["details"] = json!("Right");
    right["overview"] = json!("Ignore me");
    let (a_result, b_result) = std::thread::scope(|s| {
        let task = s.spawn(|| a.content("document_append", left));
        let result = b.content("document_append", right);
        (task.join().unwrap(), result)
    });
    assert_ne!(a_result["revision"], b_result["revision"]);
    let saved = a.document(REPORT);
    assert_eq!(saved["revision"], 3);
    assert_eq!(saved["overview"], "Decisions");
    let expected = if a_result["revision"] == 2 {
        "First\n\nLeft\n\nRight"
    } else {
        "First\n\nRight\n\nLeft"
    };
    assert_eq!(saved["details"], expected);
}

#[test]
fn append_checks_the_target_and_requires_valid_content() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let mut a = Client::start(tmp.path(), &dir);
    a.session = Some("ses_a");
    a.select("shipping");
    for bad in [
        json!({"key":REPORT,"details":"No summary"}),
        json!({"key":REPORT,"details":"Bad summary","overview":" "}),
        json!({"key":"plan","details":"Reserved","overview":"Notes"}),
        json!({"key":REPORT,"details":" \n","overview":"Notes"}),
        json!({"key":REPORT,"details":"Future","overview":"Notes","revision":1}),
    ] {
        assert_eq!(a.call("document_append", bad)["isError"], true);
    }
    assert_eq!(a.content("plan_list", json!({}))["plans"], json!([]));
    a.session = None;
    let first = json!({"name":"shipping","key":REPORT,"details":"First","overview":"Notes"});
    let mut saved = a.content("document_append", first);
    saved["details"] = json!("Delayed");
    for key in ["branch", "remote"] {
        let mut wrong = saved.clone();
        wrong[key] = json!("other");
        assert_eq!(a.call("document_append", wrong)["isError"], true);
    }
    a.session = Some("ses_a");
    a.select("other");
    assert_eq!(a.call("document_append", saved)["isError"], true);
    assert!(a.document(REPORT)["overview"].is_null());
    a.select("shipping");
    assert_eq!(a.document(REPORT)["details"], "First");
}

#[test]
fn append_rejects_delayed_entries_after_archive_even_when_the_key_is_reused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    let first = json!({"key":REPORT,"overview":"Notes","details":"Old"});
    let mut stale = client.content("document_append", first.clone());
    stale["details"] = json!("Late");
    let mut target = client.read();
    target.as_object_mut().unwrap().remove("overview");
    target["documents"] = json!({REPORT:1});
    client.content("plan_archive", target);
    assert_eq!(client.call("document_append", first)["isError"], true);
    let mut fresh = client.content("document_read", json!({"key":REPORT}));
    fresh["overview"] = json!("New");
    fresh["details"] = json!("Fresh");
    let mut saved = client.content("document_append", fresh);
    assert_eq!(saved["revision"], 3);
    assert_eq!(client.call("document_append", stale)["isError"], true);
    let blind = json!({"key":REPORT,"details":"No revision"});
    assert_eq!(client.call("document_append", blind)["isError"], true);
    saved["details"] = json!("Next");
    client.content("document_append", saved);
    assert_eq!(client.document(REPORT)["details"], "Fresh\n\nNext");
}

#[test]
fn archiving_rejects_stale_documents_and_starts_a_clean_task() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let mut a = Client::start(tmp.path(), &dir);
    a.session = Some("ses_a");
    a.select("shipping");
    a.save_document(REPORT, "First", "retired");
    let mut target = a.read();
    target.as_object_mut().unwrap().remove("overview");
    assert_eq!(a.call("plan_archive", target.clone())["isError"], true);
    target["documents"] = json!({REPORT:1});
    a.save_document(REPORT, "Second", "updated");
    assert_eq!(a.call("plan_archive", target.clone())["isError"], true);
    let stale = a.document(REPORT);
    a.save_document("research", "Finding", "also archived");
    target["documents"] = json!({REPORT:2, "research":1});
    a.content("plan_archive", target);
    assert_eq!(a.call("document_list", json!({}))["isError"], true);
    assert_eq!(a.content("plan_list", json!({}))["plans"], json!([]));
    a.select("shipping");
    let blank = a.document(REPORT);
    assert_eq!(blank["overview"], Value::Null);
    assert_eq!(blank["revision"], 3);
    assert_eq!(a.call("document_update", stale)["isError"], true);
    assert_eq!(
        a.content("document_list", json!({}))["documents"],
        json!([])
    );
    assert_eq!(a.save_document(REPORT, "New", "fresh")["revision"], 4);
    for rev in [1, 2, 3] {
        assert_eq!(
            a.call("document_read", json!({"key":REPORT,"revision":rev}))["isError"],
            true
        );
    }
    assert!(a.document("research")["overview"].is_null());
}

#[test]
fn delayed_first_save_cannot_cross_task_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    git(&dir, &["switch", "-c", "main"]);
    let mut writer = Client::start(tmp.path(), &dir);
    let mut owner = Client::start(tmp.path(), &dir);
    writer.session = Some("ses_writer");
    owner.session = Some("ses_owner");
    writer.select("shipping");
    owner.select("shipping");
    owner.save("Initial plan", "");
    for _ in 0..2 {
        let mut delayed = writer.document(REPORT);
        delayed["overview"] = json!("Old task");
        delayed["details"] = json!("Stale report");
        let mut target = owner.read();
        target.as_object_mut().unwrap().remove("overview");
        owner.content("plan_archive", target);
        owner.select("shipping");
        owner.save("Replacement plan", "");
        writer.select("shipping");
        for tool in ["document_update", "document_append"] {
            let rejected = writer.call(tool, delayed.clone());
            assert_eq!(rejected["isError"], true, "{rejected}");
        }
        assert!(writer.document(REPORT)["overview"].is_null());
    }
    writer.save_document(REPORT, "Fresh", "Current report");
    assert_eq!(owner.document(REPORT)["details"], "Current report");
}

#[test]
fn document_only_tasks_are_listed_but_are_not_child_plans() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    let child = "feature/checkout--tax";
    git(&dir, &["switch", "-c", child]);
    client.save_document(REPORT, "Ready", "Tax review");
    let tasks = client.content("plan_list", json!({}));
    assert_eq!(tasks["plans"], json!([client.read()]));
    git(&dir, &["switch", "-c", "feature/checkout"]);
    for args in [json!({}), json!({"branch":child})] {
        assert_eq!(client.content("plan_children", args)["children"], json!([]));
    }
}

#[test]
fn unnamed_documents_follow_worktrees_and_validate_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let first = repo(state, "shop");
    let second = repo(state, "another");
    let mut a = Client::start(state, &first);
    for key in ["plan", "", " spaces", "bad\nkey"] {
        assert_eq!(a.call("document_read", json!({"key":key}))["isError"], true);
    }
    assert!(
        a.save_document(REPORT, "Ready", "body")
            .get("name")
            .is_none()
    );
    let mut invalid = a.document(REPORT);
    invalid["overview"] = json!(" ");
    assert_eq!(a.call("document_update", invalid)["isError"], true);
    let mut wrong = a.document(REPORT);
    wrong["remote"] = json!("other");
    assert_eq!(a.call("document_update", wrong)["isError"], true);
    let stale = a.document(REPORT);
    git(&first, &["switch", "-c", "other"]);
    assert_eq!(a.call("document_update", stale.clone())["isError"], true);
    assert_eq!(a.document(REPORT)["revision"], 0);
    drop(a);
    assert_eq!(Client::start(state, &second).document(REPORT), stale);
    std::fs::remove_dir_all(first).unwrap();
    assert!(archive(state, false).is_empty());
    std::fs::remove_dir_all(second).unwrap();
    assert!(archive(state, false).contains("feature/checkout"));
    let mut fresh = Client::start(state, &repo(state, "fresh"));
    assert!(fresh.document(REPORT)["overview"].is_null());
    assert_eq!(fresh.call("document_update", stale)["isError"], true);
}

#[test]
fn default_branches_need_distinct_names_and_features_keep_one_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/stable/release",
        ],
    );
    let mut client = Client::start(tmp.path(), &dir);
    for branch in ["main", "master", "stable/release"] {
        git(&dir, &["switch", "-c", branch]);
        let list = client.content("plan_list", json!({}));
        assert_eq!(list["requires_name"], true);
        assert_eq!(list["plans"], json!([]));
        assert_eq!(client.call("plan_read", json!({}))["isError"], true);
        for invalid in ["", "  ", " tabs", "bad\nname"] {
            assert_eq!(
                client.call("plan_read", json!({"name":invalid}))["isError"],
                true
            );
        }
        for name in ["waybar", "neovim"] {
            let mut plan = client.content("plan_read", json!({"name":name}));
            assert_eq!(plan["revision"], 0);
            assert_eq!(plan["name"], name);
            plan["overview"] = json!(name);
            plan["details"] = json!("long notes");
            let mut unnamed = plan.clone();
            unnamed.as_object_mut().unwrap().remove("name");
            assert_eq!(client.call("plan_update", unnamed)["isError"], true);
            assert_eq!(client.content("plan_update", plan)["revision"], 1);
        }
        let list = client.content("plan_list", json!({}));
        assert_eq!(list["plans"].as_array().unwrap().len(), 2);
        assert_eq!(list["plans"][0]["overview"], "neovim");
        assert_eq!(list["plans"][1]["overview"], "waybar");
        assert!(list["plans"][0].get("details").is_none());
    }

    git(
        &dir,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    let old = client.content("plan_read", json!({"name":"waybar"}));
    assert_eq!(old["overview"], "waybar");
    assert_eq!(
        client.call("plan_read", json!({"name":"new-task"}))["isError"],
        true
    );
    git(&dir, &["switch", "-c", "feature/main"]);
    assert_eq!(
        client.content("plan_list", json!({}))["requires_name"],
        false
    );
    assert_eq!(
        client.call("plan_read", json!({"name":"waybar"}))["isError"],
        true
    );
    assert!(client.save("Feature", "notes").get("name").is_none());
}

#[test]
fn child_can_discover_named_parent_plans_without_selecting_one() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(&dir, &["switch", "-c", "master"]);
    let mut client = Client::start(tmp.path(), &dir);
    for name in ["waybar", "neovim"] {
        let mut plan = client.content("plan_read", json!({"name":name}));
        plan["overview"] = json!(name);
        plan["details"] = json!(format!("Details for {name}"));
        client.content("plan_update", plan);
    }
    git(&dir, &["switch", "-c", "master--clock"]);
    let parent = client.content("plan_parent", json!({}));
    assert_eq!(parent["choices"]["plans"].as_array().unwrap().len(), 2);
    assert!(parent["choices"]["plans"][0].get("details").is_none());
    let parent = client.content("plan_parent", json!({"name":"waybar","details":true}));
    assert_eq!(parent["parent"]["details"], "Details for waybar");
    assert_eq!(
        client.call("plan_update", parent["parent"].clone())["isError"],
        true
    );
    assert!(client.save("Clock", "notes").get("name").is_none());
}

#[test]
fn archive_missing_only_checks_the_roots_for_each_name() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let first = repo(state, "shop");
    let second = repo(state, "another");
    for (dir, name) in [(&first, "waybar"), (&second, "neovim")] {
        git(dir, &["switch", "-c", "main"]);
        let mut client = Client::start(state, dir);
        let mut plan = client.content("plan_read", json!({"name":name}));
        plan["overview"] = json!(name);
        client.content("plan_update", plan);
    }
    std::fs::remove_dir_all(&first).unwrap();
    assert!(archive(state, false).contains("main waybar"));
    let mut client = Client::start(state, &second);
    let list = client.content("plan_list", json!({}));
    assert_eq!(list["plans"].as_array().unwrap().len(), 1);
    assert_eq!(list["plans"][0]["name"], "neovim");
}

#[test]
fn named_tasks_remain_available_when_the_default_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/trunk",
        ],
    );
    git(&dir, &["switch", "-c", "trunk"]);
    let mut client = Client::start(tmp.path(), &dir);
    for name in ["default", "other"] {
        let mut plan = client.select(name);
        plan["overview"] = json!(name);
        client.content("plan_update", plan);
    }
    client.session = Some("ses_draft");
    client.select("draft");
    git(
        &dir,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    assert_eq!(client.read()["overview"], "default");
    let plan = client.content("plan_read", json!({"name":"default"}));
    assert_eq!(plan["overview"], "default");
    assert_eq!(client.content("plan_update", plan)["revision"], 2);

    let mut unnamed = client.save_document(REPORT, "Default", "First");
    assert!(unnamed.get("name").is_none());
    client.select("other");
    client.save_document(REPORT, "Other", "Second");
    unnamed["details"] = json!("Late");
    assert_eq!(client.call("document_append", unnamed)["isError"], true);
    client.content("document_append", json!({"key":REPORT,"details":"Third"}));
    assert_eq!(client.document(REPORT)["details"], "Second\n\nThird");

    git(&dir, &["switch", "-c", "trunk--layout"]);
    let parent = client.content("plan_parent", json!({}));
    assert_eq!(parent["choices"]["plans"][0]["name"], "default");
    assert_eq!(parent["choices"]["plans"][1]["name"], "other");
}

#[test]
fn session_selection_survives_restarts_and_stays_with_its_task() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(&dir, &["switch", "-c", "master"]);
    let mut shared = Client::start(tmp.path(), &dir);
    shared.session = Some("ses_a");
    let draft = shared.select("waybar");
    assert_eq!(draft["revision"], 0);
    assert_eq!(shared.read(), draft);
    let waybar = shared.save("Add a clock", "12-hour");

    shared.session = Some("ses_b");
    assert_eq!(shared.call("plan_read", json!({}))["isError"], true);
    shared.select("neovim");
    let neovim = shared.save("Enable LSP", "rust-analyzer");
    assert_eq!(
        shared.content("plan_read", json!({"name":"waybar"})),
        waybar
    );
    assert_eq!(shared.call("plan_update", waybar.clone())["isError"], true);
    assert_eq!(shared.read(), neovim);

    let mut other = Client::start(tmp.path(), &dir);
    other.session = Some("ses_a");
    assert_eq!(other.read(), waybar);
    other.select("neovim");
    shared.session = Some("ses_a");
    assert_eq!(shared.read(), neovim);
    assert_eq!(shared.call("plan_update", waybar.clone())["isError"], true);
    shared.select("waybar");
    drop(shared);
    let mut resumed = Client::start(tmp.path(), &dir);
    resumed.session = Some("ses_a");
    assert_eq!(resumed.read(), waybar);
    resumed.session = Some("ses_b");
    assert_eq!(resumed.read(), neovim);
    git(
        &dir,
        &["remote", "set-url", "origin", "git@example.test:other.git"],
    );
    assert_eq!(resumed.call("plan_read", json!({}))["isError"], true);
    git(
        &dir,
        &["remote", "set-url", "origin", "git@example.test:shop.git"],
    );
    assert_eq!(resumed.read(), neovim);
    git(&dir, &["switch", "-c", "main"]);
    assert_eq!(resumed.call("plan_read", json!({}))["isError"], true);
    git(&dir, &["switch", "-c", "feature"]);
    assert!(resumed.read().get("name").is_none());
    assert_eq!(
        resumed.call("plan_select", json!({"name":"extra"}))["isError"],
        true
    );
}

#[test]
fn anonymous_clients_use_explicit_names_without_shared_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(&dir, &["switch", "-c", "main"]);
    let mut client = Client::start(tmp.path(), &dir);
    let mut plan = client.select("keyboard");
    plan["overview"] = json!("Shortcuts");
    client.content("plan_update", plan);
    assert_eq!(client.call("plan_read", json!({}))["isError"], true);
    let plan = client.content("plan_read", json!({"name":"keyboard"}));
    assert_eq!(plan["overview"], "Shortcuts");
}

#[test]
fn manual_archive_isolates_tasks_and_clears_their_selections() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "dotfiles");
    git(&dir, &["switch", "-c", "master"]);
    let mut a = Client::start(tmp.path(), &dir);
    let mut b = Client::start(tmp.path(), &dir);
    a.session = Some("ses_a");
    b.session = Some("ses_b");
    a.select("keyboard");
    let stale = a.save("Keys", "Old bindings");
    b.select("keyboard");
    let saved = b.save("Shortcuts", "New bindings");
    let key = |p: &Value| {
        json!({
            "remote": p["remote"], "branch": p["branch"], "name": p["name"], "revision": p["revision"]
        })
    };
    assert_eq!(a.call("plan_archive", key(&stale))["isError"], true);
    b.select("editor");
    let editor = b.save("Editor", "Settings");
    assert_eq!(b.call("plan_archive", key(&saved))["isError"], true);
    let mut wrong = key(&saved);
    wrong["name"] = Value::Null;
    assert_eq!(a.call("plan_archive", wrong)["isError"], true);
    let mut wrong = key(&saved);
    wrong["remote"] = json!("git@example.test:other.git");
    assert_eq!(a.call("plan_archive", wrong)["isError"], true);
    git(&dir, &["switch", "-c", "master--clock"]);
    assert_eq!(a.call("plan_archive", key(&saved))["isError"], true);
    git(&dir, &["switch", "-c", "master"]);
    let mut c = Client::start(tmp.path(), &dir);
    c.session = Some("ses_c");
    assert_eq!(c.select("keyboard"), saved);
    let blank = a.content("plan_archive", key(&saved));
    assert_eq!(blank["revision"], 3);
    assert!(blank["overview"].is_null());
    assert_eq!(a.call("plan_read", json!({}))["isError"], true);
    assert_eq!(c.call("plan_read", json!({}))["isError"], true);
    assert_eq!(b.read(), editor);
    assert_eq!(b.content("plan_list", json!({}))["plans"], json!([editor]));
    assert_eq!(c.call("plan_update", saved)["isError"], true);
    assert_eq!(a.call("plan_archive", key(&blank))["isError"], true);
    assert_eq!(c.select("keyboard"), blank);
    assert!(
        c.content("plan_read", json!({"details":true}))
            .get("details")
            .is_none()
    );
    assert_eq!(c.save("New work", "Notes")["revision"], 4);
}

#[test]
fn cli_documents_matches_mcp_for_the_selected_task_and_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    let cli = |args: &[&str]| {
        command(tmp.path())
            .current_dir(&dir)
            .args(["documents", "--session-id", "ses_a"])
            .args(args)
            .output()
            .unwrap()
    };
    let read = |args: &[&str]| -> Value {
        let output = cli(args);
        assert!(output.status.success(), "{output:?}");
        let mut value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            value.as_object_mut().unwrap().remove("archive_revision"),
            Some(json!(0))
        );
        value
    };

    client.save_document("-notes", "Tax", "## Rates");
    client.content("decisions_append", json!({"details":"First"}));
    client.content("decisions_append", json!({"details":"Next"}));
    let index = client.content("document_list", json!({}));
    assert_eq!(index["documents"][0]["key"], "decisions");
    assert_eq!(read(&[]), index);
    assert_eq!(
        read(&["--key=decisions", "--revision", "1"]),
        client.content("decisions_read", json!({"revision":1}))
    );
    assert_eq!(read(&["--key=-notes"]), client.document("-notes"));
    let mut target = client.read();
    target.as_object_mut().unwrap().remove("overview");
    target["documents"] = json!({"-notes": 1, "decisions": 2});
    client.content("plan_archive", target);
    client.save_document("-notes", "Replacement", "## Fresh task");
    for args in [&[][..], &["--key=-notes"][..]] {
        let result: Value = serde_json::from_slice(&cli(args).stdout).unwrap();
        assert_eq!(result["archive_revision"], 3);
    }

    git(&dir, &["switch", "-c", "master"]);
    assert!(!cli(&[]).status.success());
    client.session = Some("ses_a");
    client.select("shipping");
    client.save_document(REPORT, "Open", "## Findings\n- Issue");
    let first = client.document(REPORT);
    client.save_document(REPORT, "Fixed", "## Findings\n- Issue fixed");
    assert_eq!(read(&[]), client.content("document_list", json!({})));
    assert_eq!(read(&["--key", REPORT]), client.document(REPORT));
    assert_eq!(read(&["--key", REPORT, "--revision", "1"]), first);
    assert!(!cli(&["--revision", "1"]).status.success());
    assert!(!cli(&["--key", REPORT, "--revision", "3"]).status.success());
    client.select("other");
    assert_eq!(
        read(&["--name", "shipping", "--key", REPORT, "--revision", "1"]),
        first
    );
    assert_eq!(read(&[])["documents"], json!([]));
}

#[test]
fn cli_read_matches_mcp_in_the_current_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut client = Client::start(tmp.path(), &dir);
    let cli = |args: &[&str]| {
        command(tmp.path())
            .current_dir(&dir)
            .arg("read")
            .args(args)
            .output()
            .unwrap()
    };
    let read = |args: &[&str]| -> Value {
        let output = cli(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };

    assert_eq!(read(&[]), client.read());
    let saved = client.save("Receipt", "## Checklist\n- [ ] Tax");
    assert_eq!(read(&[]), saved);
    assert_eq!(read(&["--session-id", "ses_a"]), saved);
    assert_eq!(
        read(&["--details"]),
        client.content("plan_read", json!({"details": true}))
    );
    git(&dir, &["switch", "-c", "feature/checkout--tax"]);
    assert!(read(&[])["overview"].is_null());

    git(&dir, &["switch", "-c", "master"]);
    client.session = Some("ses_a");
    client.select("receipt");
    let receipt = client.save("Receipt", "Receipt notes");
    client.session = Some("ses_b");
    client.select("tax");
    let tax = client.save("Tax", "Tax notes");
    assert!(!cli(&[]).status.success());
    assert!(!cli(&["--session-id", "ses_unknown"]).status.success());
    assert_eq!(read(&["--name", "receipt"]), receipt);
    assert_eq!(read(&["--session-id", "ses_a", "--name", "tax"]), tax);
    assert_eq!(read(&["--session-id", "ses_a"]), receipt);
    assert_eq!(
        read(&["--session-id", "ses_b", "--details"]),
        client.content("plan_read", json!({"details": true}))
    );
}

#[test]
fn plan_mode_and_independent_backends() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let repo = repo(state, "shop");
    let mut a = Client::start(state, &repo);
    let mut b = Client::start(state, &repo);
    let tools = a.request("tools/list", json!({}));
    let update = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "plan_update")
        .unwrap();
    assert!(
        update["description"]
            .as_str()
            .unwrap()
            .contains("Plan mode")
    );
    assert_eq!(update["annotations"]["destructiveHint"], false);
    assert_eq!(update["annotations"]["readOnlyHint"], false);

    let mut first = a.read();
    let stale = b.read();
    assert_eq!(first["revision"], 0);
    assert_eq!(first["branch"], "feature/checkout");
    first["overview"] = json!("Next: receipt");
    first["details"] = json!("## Checklist\n- [ ] Tax");
    assert_eq!(a.call("plan_update", first)["isError"], false);
    let current = b.read();
    assert_eq!(current["overview"], "Next: receipt");
    assert!(current.get("details").is_none());
    let mut conflicting = stale;
    conflicting["overview"] = json!("Stale");
    let error = b.call("plan_update", conflicting);
    assert_eq!(error["isError"], true);
    assert!(
        error["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("conflict")
    );
    assert_eq!(
        b.call("plan_read", json!({"details":true}))["structuredContent"]["details"],
        "## Checklist\n- [ ] Tax"
    );
    git(&repo, &["switch", "-c", "feature/checkout--tax"]);
    assert!(b.read()["overview"].is_null());
    assert_eq!(b.call("plan_update", current)["isError"], true);
}

#[test]
fn concurrent_edits_have_one_winner_and_remote_changes_isolate_plans() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "shop");
    let mut a = Client::start(tmp.path(), &dir);
    let mut b = Client::start(tmp.path(), &dir);
    let mut left = a.read();
    let mut right = b.read();
    left["overview"] = json!("Left");
    right["overview"] = json!("Right");
    let (a_result, b_result) = std::thread::scope(|s| {
        let task = s.spawn(|| a.call("plan_update", left));
        let result = b.call("plan_update", right);
        (task.join().unwrap(), result)
    });
    assert_ne!(a_result["isError"], b_result["isError"]);
    let saved = a.read();
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved, b.read());

    git(
        &dir,
        &["remote", "set-url", "origin", "git@example.test:other.git"],
    );
    assert!(a.read()["overview"].is_null());
    assert_eq!(a.call("plan_update", saved)["isError"], true);
    assert!(b.read()["overview"].is_null());
}

fn archive(state: &Path, dry_run: bool) -> String {
    let mut cli = command(state);
    cli.current_dir(state).arg("archive-missing");
    if dry_run {
        cli.arg("--dry-run");
    }
    let result = cli.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn linked_worktrees_read_live_plans_without_copying_or_changing_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    commit(&dir, "Initial");
    let child = "feature/checkout--tax";
    git(&dir, &["worktree", "add", "-qb", child, "../tax"]);
    let mut parent = Client::start(state, &dir);
    let mut tax = Client::start(state, &state.join("tax"));
    let missing = tax.content("plan_parent", json!({}));
    assert_eq!(missing["parent"]["branch"], "feature/checkout");
    assert_eq!(missing["parent"].get("overview"), Some(&Value::Null));
    assert_eq!(
        parent.content("plan_parent", json!({})),
        json!({"parent": null})
    );
    let original = parent.save("Checkout", "Tax and receipts");
    assert_eq!(tax.content("plan_parent", json!({}))["parent"], original);
    assert!(tax.read()["overview"].is_null());
    assert_eq!(tax.call("plan_update", original.clone())["isError"], true);
    let child_plan = tax.save("Tax ready", "Tests passed");
    assert_eq!(
        parent.call("plan_update", child_plan.clone())["isError"],
        true
    );
    assert_eq!(parent.read(), original);
    let list = parent.content("plan_children", json!({}));
    assert_eq!(list["children"].as_array().unwrap().len(), 1);
    assert_eq!(list["children"][0]["overview"], "Tax ready");
    assert!(list["children"][0].get("details").is_none());
    let full = parent.content("plan_children", json!({"branch": child}));
    assert_eq!(full["children"][0]["details"], "Tests passed");
    parent.save("Revised", "Discounts first");
    assert_eq!(
        tax.content("plan_parent", json!({"details":true}))["parent"]["details"],
        "Discounts first"
    );
    assert_eq!(tax.read(), child_plan);

    drop(tax);
    git(&dir, &["worktree", "remove", "../tax"]);
    assert!(archive(state, false).contains(child));
    assert_eq!(
        parent.content("plan_children", json!({}))["children"],
        json!([])
    );
    assert_eq!(
        parent.content("plan_children", json!({"branch":child}))["children"],
        json!([])
    );
    assert_eq!(parent.read()["overview"], "Revised");
}

#[test]
fn local_commit_ancestry_tracks_delivery_and_further_child_work() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    commit(&dir, "Initial");
    let child = "feature/checkout--receipt";
    git(&dir, &["worktree", "add", "-qb", child, "../receipt"]);
    let fork = state.join("receipt");
    let mut parent = Client::start(state, &dir);
    let mut receipt = Client::start(state, &fork);
    receipt.save("Receipt in progress", "");
    let mut status =
        || parent.content("plan_children", json!({}))["children"][0]["local_git"].clone();

    commit(&fork, "Implement receipt");
    let before = status();
    assert_eq!(before["tip_in_parent"], false);
    git(&dir, &["merge", "--ff-only", child]);
    commit(&dir, "Parent continues");
    let after = status();
    assert_eq!(after["tip_in_parent"], true);
    assert_eq!(after["child_tip"], before["child_tip"]);
    assert_ne!(after["parent_tip"], before["parent_tip"]);

    commit(&fork, "Improve receipt");
    let next = status();
    assert_eq!(next["tip_in_parent"], false);
    assert_ne!(next["child_tip"], after["child_tip"]);
    assert_eq!(next["parent_tip"], after["parent_tip"]);
}

#[test]
fn shallow_history_can_prove_inclusion_but_not_exclusion() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    let child = "feature/checkout--tax";
    commit(&dir, "Tax");
    git(&dir, &["switch", "-c", child]);
    Client::start(state, &dir).save("Tax ready", "");
    git(&dir, &["switch", "feature/checkout"]);
    commit(&dir, "After tax");
    git(
        state,
        &[
            "clone",
            "-q",
            "--no-local",
            "--depth=1",
            "--no-single-branch",
            "shop",
            "shallow",
        ],
    );
    let shallow = state.join("shallow");
    git(&shallow, &["branch", child, &format!("origin/{child}")]);
    git(
        &shallow,
        &["remote", "set-url", "origin", "git@example.test:shop.git"],
    );
    let mut parent = Client::start(state, &shallow);
    let mut status = || parent.content("plan_children", json!({}))["children"][0].clone();
    assert_eq!(status().get("local_git"), Some(&Value::Null));
    git(&shallow, &["branch", "-f", child, "HEAD"]);
    assert_eq!(status()["local_git"]["tip_in_parent"], true);
}

#[test]
fn relationships_are_literal_one_level_and_local_to_the_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    let mut client = Client::start(state, &dir);
    for branch in [
        "ab_%--z",
        "ab_%--a",
        "ab_%--",
        "ab_%--a--b",
        "AB_%--c",
        "ab_X--c",
    ] {
        git(&dir, &["switch", "-c", branch]);
        client.save(branch, "notes");
    }
    git(&dir, &["switch", "-c", "ab_%"]);
    let children = client.content("plan_children", json!({}));
    let names: Vec<_> = children["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|plan| plan["branch"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ab_%--a", "ab_%--z"]);
    assert_eq!(children["children"][0].get("local_git"), Some(&Value::Null));
    for branch in ["ab_%--a--b", "AB_%--c", "ab_X--c", "ab_%"] {
        assert_eq!(
            client.call("plan_children", json!({"branch":branch}))["isError"],
            true
        );
    }
    git(
        &dir,
        &["remote", "set-url", "origin", "git@example.test:other.git"],
    );
    assert_eq!(
        client.content("plan_children", json!({}))["children"],
        json!([])
    );
}

#[test]
fn archive_requires_every_known_worktree_folder_to_be_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let first = repo(state, "shop");
    let second = repo(state, "another checkout");
    let nested = first.join("src");
    std::fs::create_dir(&nested).unwrap();
    let mut client = Client::start(state, &nested);
    let mut plan = client.read();
    plan["overview"] = json!("Receipt");
    let saved = client.call("plan_update", plan)["structuredContent"].clone();
    drop(client);

    std::fs::remove_dir(&nested).unwrap();
    assert!(archive(state, false).is_empty());
    assert_eq!(Client::start(state, &second).read(), saved);
    std::fs::remove_dir_all(&first).unwrap();
    std::fs::remove_dir_all(second.join(".git")).unwrap();
    assert!(archive(state, false).is_empty());
    std::fs::remove_dir(&second).unwrap();
    assert!(archive(state, true).contains("Would archive"));
    assert!(archive(state, false).contains("Archived"));
    assert!(archive(state, false).is_empty());

    let mut fresh = Client::start(state, &repo(state, "new"));
    let mut empty = fresh.read();
    assert!(empty["overview"].is_null());
    assert_eq!(fresh.call("plan_update", saved)["isError"], true);
    empty["overview"] = json!("New feature");
    assert_eq!(fresh.call("plan_update", empty)["isError"], false);
}

#[test]
fn archive_treats_a_replacement_file_as_a_missing_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    let mut client = Client::start(state, &dir);
    let mut plan = client.read();
    plan["overview"] = json!("Receipt");
    assert_eq!(client.call("plan_update", plan)["isError"], false);
    drop(client);

    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "keep").unwrap();
    assert!(archive(state, false).contains("Archived"));
    assert_eq!(std::fs::read_to_string(dir).unwrap(), "keep");
}

#[cfg(unix)]
#[test]
fn archive_skips_inaccessible_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path();
    let dir = repo(state, "shop");
    let mut client = Client::start(state, &dir);
    let mut plan = client.read();
    plan["overview"] = json!("Keep this");
    let saved = client.call("plan_update", plan)["structuredContent"].clone();
    drop(client);

    // A symlink loop makes metadata fail even when the tests run as root.
    std::fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&dir, &dir).unwrap();
    let output = command(state).arg("archive-missing").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Skipping"));
    std::fs::remove_file(dir).unwrap();
    assert_eq!(Client::start(state, &repo(state, "shop")).read(), saved);
}
