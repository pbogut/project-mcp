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
    let mut command = Command::new(env!("CARGO_BIN_EXE_plan-mcp"));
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
}

impl Drop for Client {
    fn drop(&mut self) {
        self.process.stdin.take();
        self.process.wait().unwrap();
    }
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
