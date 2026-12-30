use super::*;

#[test]
fn repositories_are_found_under_a_project_folder() {
    let root = std::env::temp_dir().join(format!("polaris-repos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for d in ["app/.git", "app/inner/.git", "libs/core/.git", "node_modules/pkg/.git", ".hidden/x/.git", "docs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    // A worktree or submodule has a `.git` file, not a folder.
    std::fs::create_dir_all(root.join("libs/wt")).unwrap();
    std::fs::write(root.join("libs/wt/.git"), "gitdir: elsewhere").unwrap();
    assert_eq!(repos_in(&root), [root.join("app"), root.join("libs/core"), root.join("libs/wt")]);
    // A repository holding another: both, the one with no remote last.
    assert_eq!(repos_in(&root.join("app")), [root.join("app/inner"), root.join("app")]);
    assert_eq!(repos_in(&root.join("app/inner")), [root.join("app/inner")]);
    assert!(repos_in(&root.join("docs")).is_empty());
    // One that can push comes first.
    let real = root.join("real");
    std::fs::create_dir_all(real.join("sub/.git")).unwrap();
    let git = |args: &[&str]| assert!(crate::platform::cmd("git").arg("-C").arg(&real).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "https://example.com/o/r.git"]);
    assert_eq!(repos_in(&real), [real.clone(), real.join("sub")]);
    std::fs::remove_dir_all(&root).ok();
}

fn commit(subject: &str) -> crate::git::Commit {
    crate::git::Commit { hash: "abc".into(), subject: subject.into(), author: "a".into(), when: "now".into() }
}

#[test]
fn a_new_pull_request_starts_from_the_branch() {
    let mut o = Outline { gh: true, branch: "fix/open-folder".into(), remote: "origin".into(), base: "main".into(), ..Default::default() };
    assert_eq!(o.suggested_title(), "Open folder");
    o.commits = vec![commit("Open folders with gio")];
    assert_eq!(o.suggested_title(), "Open folders with gio");
    assert_eq!(o.suggested_body(), "");
    o.commits.insert(0, commit("Second"));
    assert_eq!(o.suggested_body(), "- Open folders with gio\n- Second");
    assert_eq!(branch_from_title("Fix the “Open folder” button!"), "fix-the-open-folder-button");
    assert_eq!(branch_from_title("  "), "");
}

#[test]
fn plans_are_checked_before_anything_changes() {
    let o = Outline { gh: true, branch: "main".into(), remote: "origin".into(), base: "main".into(), push_repo: Some("o/r".into()), ..Default::default() };
    let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "T".into(), ..Default::default() };
    assert!(check_plan(&o, &plan).unwrap_err().contains("new branch"));
    let on_branch = Plan { new_branch: Some("fix".into()), ..plan.clone() };
    assert!(check_plan(&o, &on_branch).unwrap_err().contains("Nothing to propose"));
    let with_work = Outline { uncommitted: vec![crate::model::FileChange { path: "a".into(), added: 1, removed: 0 }], ..o.clone() };
    assert!(check_plan(&with_work, &Plan { commit: true, ..on_branch.clone() }).is_ok());
    assert!(check_plan(&with_work, &Plan { commit: true, new_branch: Some("main".into()), ..on_branch.clone() }).is_err());
    assert!(check_plan(&with_work, &Plan { commit: true, new_branch: Some("-x".into()), ..on_branch.clone() }).is_err());
    assert!(check_plan(&Outline { gh: false, ..with_work.clone() }, &Plan { commit: true, ..on_branch }).unwrap_err().contains("gh"));
    assert!(check_plan(&with_work, &Plan { title: " ".into(), ..plan.clone() }).unwrap_err().contains("title"));
    let to = Plan { commit: true, new_branch: Some("fix".into()), ..plan };
    assert!(check_plan(&with_work, &Plan { repo: String::new(), ..to.clone() }).unwrap_err().contains("repository"));
    assert!(check_plan(&Outline { push_repo: None, ..with_work }, &to).unwrap_err().contains("not on GitHub"));
}

#[test]
fn the_agent_is_asked_for_the_description_only() {
    let o = Outline { branch: "fix".into(), remote: "origin".into(), base: "main".into(), commits: vec![commit("Second"), commit("First")], ..Default::default() };
    let p = describe_prompt(&o, "main", "fix", "Fix it", "+a", "\nAdditional instructions:\nRhyme.\n", None);
    assert!(p.contains("\"Changes\" list") && p.contains("is below.\n\nAdditional instructions:\nRhyme.\n\nBranch: fix"));
    let by = describe_prompt(&o, "main", "fix", "Fix it", "+a", "", Some("## What"));
    assert!(!by.contains("\"Changes\" list") && by.contains("The repository's template:\n## What\n\nBranch: fix"));
    assert!(p.contains("Branch: fix → main") && p.contains("Title: Fix it") && p.contains("```diff\n+a\n```"));
    assert!(p.find("First").unwrap() < p.find("Second").unwrap(), "oldest commit first");
    assert!(describe_prompt(&o, "main", "fix", " ", "", "", None).contains("Title: (none yet)"));
    assert_eq!(clean_description("```markdown\n## Summary\nX\n```\n"), "## Summary\nX");
    assert_eq!(clean_description("  plain\n"), "plain");
    assert_eq!(cap("ééé".into(), 3), "é\n\n[diff cut here: too long to include whole]");
}

#[test]
fn github_repositories_are_read_from_addresses() {
    for url in ["https://github.com/o/r.git", "https://github.com/o/r", "git@github.com:o/r.git", "ssh://git@github.com/o/r", "https://user@github.com/o/r/", "https://www.github.com/o/r"] {
        assert_eq!(github_repo(url).as_deref(), Some("o/r"), "{url}");
    }
    assert_eq!(github_repo("https://gitlab.com/o/r.git"), None);
    assert_eq!(github_repo("https://github.com/o"), None);
    assert_eq!(parse_repo_input(" staraepp/polaris ", &Forge::GitHub).unwrap(), "staraepp/polaris");
    assert_eq!(parse_repo_input("https://github.com/staraepp/polaris/pulls", &Forge::GitHub).unwrap(), "staraepp/polaris");
    assert!(parse_repo_input("polaris", &Forge::GitHub).is_err());
    assert!(parse_repo_input("a/b/c", &Forge::GitHub).is_err());
    assert!(parse_repo_input("-x/y", &Forge::GitHub).is_err());
    assert!(parse_repo_input("o/r; rm", &Forge::GitHub).is_err());
}

#[test]
fn isolated_projects_only_push_where_the_address_says() {
    let (github, forgejo) = (Forge::GitHub, Forge::Forgejo("git.example.org/code".into()));
    for url in ["https://github.com/o/r.git", "https://me:key@github.com/O/r/", "git@github.com:o/r.git", "ssh://git@github.com:22/o/r"] {
        assert!(goes_to(url, &github, "o/r"), "{url}");
    }
    for url in ["https://git.example.org/code/o/r", "git@git.example.org:o/r.git", "ssh://git.example.org/o/r.git"] {
        assert!(goes_to(url, &forgejo, "o/r"), "{url}");
    }
    for url in [
        "",
        "o/r",
        "http://github.com/o/r",
        "ext::sh -c evil git@github.com:o/r",
        "https://github.com/o/r/../../me/other",
        "https://github.com/me/other#o/r",
        "https://evil.example/@github.com/o/r",
        "https://github.com.evil.example/o/r",
        "file:///home/me/app/@github.com/o/r",
        // A folder of the project, with hooks.
        "/home/me/app/x@github.com:o/r.git",
        "./x@github.com:o/r.git",
        // To `evil`, and an option.
        "evil:x@github.com:o/r.git",
        "-oProxyCommand=evil@github.com:o/r.git",
        "ssh://-oProxyCommand=evil@github.com/o/r.git",
        "ssh://github.com:22@evil/o/r",
    ] {
        assert!(!goes_to(url, &github, "o/r"), "{url}");
    }
}

#[test]
fn repositories_that_cannot_take_a_pull_request_are_refused() {
    let ok = parse_repo_info(r#"{"full_name":"me/r","html_url":"https://github.com/me/r","default_branch":"main","size":10,"pushed_at":"2026-01-01T00:00:00Z","archived":false,"source":{"full_name":"up/r"},"parent":{"full_name":"up/r"}}"#).unwrap();
    assert_eq!((ok.repo.as_str(), ok.default_branch.as_str(), ok.network.as_str(), ok.fork_of.as_deref()), ("me/r", "main", "up/r", Some("up/r")));
    let own = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1}"#).unwrap();
    assert_eq!(own.network, "up/r", "a repository that is no fork is its own network");
    assert!(parse_repo_info(r#"{"full_name":"a/b","default_branch":"main","archived":true}"#).unwrap_err().contains("archived"));
    assert!(parse_repo_info(r#"{"full_name":"a/b","default_branch":"","size":0,"pushed_at":null}"#).unwrap_err().contains("empty"));
    assert!(parse_repo_info("not json").is_err());
}

#[test]
fn commits_need_a_name_and_an_email() {
    assert!(check_identity("Ann", "1+ann@users.noreply.github.com").is_ok());
    assert!(check_identity(" ", "a@b.c").is_err());
    assert!(check_identity("Ann", "ann").is_err());
    assert!(check_identity("Ann", "a b@c.d").is_err());
    assert!(check_identity("Ann <x>", "a@b.c").is_err());
    let o = Outline { gh: true, branch: "fix".into(), remote: "origin".into(), base: "main".into(), push_repo: Some("o/r".into()), needs_identity: true, uncommitted: vec![crate::model::FileChange { path: "a".into(), added: 1, removed: 0 }], ..Default::default() };
    let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "T".into(), commit: true, ..Default::default() };
    assert!(check_plan(&o, &plan).unwrap_err().contains("name and email"));
    assert!(check_plan(&o, &Plan { identity: Some(("Ann".into(), "a@b.c".into())), ..plan.clone() }).is_ok());
    assert!(check_plan(&o, &Plan { commit: false, ..plan }).unwrap_err().contains("Nothing to propose"), "no commit, no identity needed");
}

#[test]
fn real_addresses_are_told_from_private_ones() {
    assert!(is_private_email("1+ann@users.noreply.github.com") && is_private_email("Ann@Users.Noreply.GitHub.com"));
    assert!(!is_private_email("ann@example.com") && !is_private_email("ann@users.noreply.github.com.evil.com"));
    assert_eq!(parse_ident("Ann Lee <ann@example.com> 1700000000 +0100"), Some(("Ann Lee".into(), "ann@example.com".into())));
    let own = vec!["ann@example.com".to_owned(), "1+ann@users.noreply.github.com".to_owned()];
    let log = "ann@example.com\nAnn@example.com\nbob@example.com\n1+ann@users.noreply.github.com\n";
    assert_eq!(exposed_emails(log, &own), ["ann@example.com"], "only yours, once; private ones are fine");
}

#[test]
fn only_github_commits_get_the_private_address() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let dir = std::env::temp_dir().join(format!("polaris-ident-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for args in [&["init", "-q"][..], &["config", "user.name", "Ann"], &["config", "user.email", "1+ann@users.noreply.github.com"]] {
        git_sync(&dir, args).unwrap();
    }
    let given = ("Bo".to_owned(), " b@o.io ".to_owned());
    assert_eq!(rt.block_on(commit_identity(&dir, true, Some(&given))).unwrap(), Some(("Bo".into(), "b@o.io".into())));
    assert_eq!(rt.block_on(commit_identity(&dir, false, None)).unwrap(), None, "another server: git's own");
    // Already private (unless this machine's environment overrides it): nothing to look up.
    if own_idents(&dir).iter().all(|(_, e)| is_private_email(e)) {
        assert_eq!(rt.block_on(commit_identity(&dir, true, None)).unwrap(), None);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pushing_rights_are_read_and_forks_get_a_free_remote_name() {
    let r = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1,"permissions":{"pull":true,"push":false}}"#).unwrap();
    assert!(!r.push && !r.can_push_branch);
    let r = parse_repo_info(r#"{"full_name":"up/r","default_branch":"main","size":1,"permissions":{"push":true}}"#).unwrap();
    assert!(r.push && r.can_push_branch);
    assert_eq!(free_remote_name(&["origin"], "me"), "fork");
    assert_eq!(free_remote_name(&["origin", "fork"], "me"), "me");
    assert_eq!(free_remote_name(&["origin", "fork", "me"], "me"), "fork-2");
}

#[test]
fn forks_are_read_from_githubs_answer() {
    let ok = r#"{"full_name":"me/polaris","owner":{"login":"me"},"parent":{"full_name":"up/polaris"},"source":{"full_name":"up/polaris"}}"#;
    assert_eq!(parse_fork(ok, "up/polaris").unwrap(), ("me/polaris".to_owned(), "me".to_owned()));
    let deep = r#"{"full_name":"me/p","owner":{"login":"me"},"parent":{"full_name":"mid/p"},"source":{"full_name":"up/p"}}"#;
    assert!(parse_fork(deep, "up/p").is_ok() && parse_fork(deep, "mid/p").is_ok());
    assert!(parse_fork(r#"{"full_name":"me/x","owner":{"login":"me"}}"#, "up/p").unwrap_err().contains("not a fork"));
    assert!(parse_fork("{}", "up/p").is_err());
}

#[test]
fn a_refusal_comes_with_its_reason() {
    let push = "To https://github.com/harbor/app\n ! [rejected]        HEAD -> main (fetch first)\nerror: failed to push some refs to 'https://github.com/harbor/app'\nhint: Updates were rejected because the remote\n";
    assert_eq!(reason(push, false), "The remote has commits that are not here. Pull them first.");
    let hidden = "remote: error: GH007: Your push would publish a private email address.\nremote: You can make your email public or disable this protection\nTo github.com:harbor/app\n ! [remote rejected] HEAD -> main (push declined due to email privacy restrictions)\nerror: failed to push some refs\n";
    assert_eq!(reason(hidden, false), "error: GH007: Your push would publish a private email address. (push declined due to email privacy restrictions)");
    let merge = "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\nPlease commit your changes or stash them before you merge.\nAborting\n";
    assert_eq!(reason(merge, false), "error: Your local changes to the following files would be overwritten by merge: a.txt Please commit your changes or stash them before you merge.");
    assert_eq!(reason("On branch main\nnothing to commit\n\n", false), "nothing to commit");
    assert_eq!(reason("1\n2\n3\n4\n5\n6\n7\n8\nhook failed\n", true), "2\n3\n4\n5\n6\n7\n8\nhook failed");
    assert_eq!(reason("\n", true), "git failed");
}

#[test]
fn a_draft_is_ready_without_its_mark() {
    assert_eq!([without_wip("WIP: Tides"), without_wip("[wip] Tides"), without_wip("Tides"), without_wip("é")], ["Tides", "Tides", "Tides", "é"]);
}

#[test]
fn only_a_missing_sign_in_is_retried() {
    assert!(needs_sign_in("git push: fatal: could not read Username for 'https://git.buwryy.net': terminal prompts disabled"));
    assert!(needs_sign_in("git push: fatal: Authentication failed for 'https://git.buwryy.net/a/p.git/'"));
    assert!(!needs_sign_in("git push: error: failed to push some refs to 'https://git.buwryy.net/a/p.git'"));
}

#[test]
fn numstat_lines_become_file_changes() {
    let f = numstat("3\t1\tsrc/a.rs\n-\t-\tlogo.png\n");
    assert_eq!((f[0].path.as_str(), f[0].added, f[0].removed), ("src/a.rs", 3, 1));
    assert_eq!((f[1].added, f[1].removed), (0, 0));
}

#[test]
fn only_the_files_in_the_list_are_committed() {
    commits_only_the_list(false);
}

#[cfg(target_os = "linux")]
#[test]
fn only_the_files_in_the_list_are_committed_when_isolated() {
    if crate::sandbox::usable() {
        commits_only_the_list(true);
    }
}

fn commits_only_the_list(isolated: bool) {
    let root = std::env::temp_dir().join(format!("polaris-listed-{}", crate::model::new_id("t")));
    let app = root.join("app");
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let write = |name: &str, text: &str| {
        std::fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
        std::fs::write(root.join(name), text).unwrap();
    };
    write("app/main.txt", "one\n");
    write("app/gone.txt", "one\n");
    write("app/old name.txt", "one\ntwo\nthree\n");
    write("app/thing", "a file\n");
    write("app/.env", "KEY=old\n");
    write("infra/prod.txt", "one\n");
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "First"]);
    // In the project's folder: an edit, a deletion, a rename, a folder in place of a file, a file
    // that git is told to forget, and a repository of its own.
    write("app/main.txt", "two\n");
    std::fs::remove_file(app.join("gone.txt")).unwrap();
    git(&app, &["mv", "old name.txt", "naïve [1].txt"]);
    std::fs::remove_file(app.join("thing")).unwrap();
    write("app/thing/in.txt", "x\n");
    git(&app, &["rm", "-q", "--cached", ".env"]);
    write("app/.gitignore", ".env\n");
    write("app/.env", "KEY=new\n");
    git(&root, &["init", "-q", "app/nested"]);
    write("app/nested/x.txt", "x\n");
    git(&app.join("nested"), &["add", "-A"]);
    git(&app.join("nested"), &["commit", "-q", "-m", "Nested"]);
    // Elsewhere in the repository.
    write("infra/prod.txt", "staged\n");
    git(&root, &["add", "infra/prod.txt"]);
    write("infra/credentials.txt", "secret\n");
    crate::sandbox::set_isolated(&app, isolated);

    let (files, left_out) = uncommitted(&app).unwrap();
    let list: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect();
    let expected = [(".env", 0, 1), (".gitignore", 1, 0), ("gone.txt", 0, 1), ("main.txt", 1, 1), ("naïve [1].txt", 3, 0), ("old name.txt", 0, 3), ("thing", 0, 1), ("thing/in.txt", 1, 0)];
    assert_eq!((list.as_slice(), left_out), (expected.as_slice(), 3));

    // A file made after the list was read is not in it.
    write("app/later.txt", "x\n");
    let commit = || {
        let ident = [("GIT_AUTHOR_NAME", "T"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "T"), ("GIT_COMMITTER_EMAIL", "t@t")];
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(commit_files(&app, &files, "Listed", &ident))
    };
    // Not halfway through a merge.
    write(".git/MERGE_HEAD", &git(&root, &["rev-parse", "HEAD"]));
    assert!(commit().unwrap_err().to_string().contains("merge"));
    std::fs::remove_file(root.join(".git/MERGE_HEAD")).unwrap();
    commit().unwrap();
    assert_eq!(
        git(&root, &["show", "-z", "--name-status", "--no-renames", "--format=", "HEAD"]).replace('\0', " "),
        "D app/.env A app/.gitignore D app/gone.txt M app/main.txt A app/naïve [1].txt D app/old name.txt D app/thing A app/thing/in.txt "
    );
    let left = "M  infra/prod.txt|?? app/later.txt|?? app/nested/|?? infra/credentials.txt|";
    assert_eq!(git(&root, &["status", "--porcelain", "-z", "--untracked-files=all"]).replace('\0', "|"), left);
    assert_eq!(std::fs::read_to_string(app.join(".env")).unwrap(), "KEY=new\n");
    // Again: nothing left to commit, and nothing goes wrong.
    commit().unwrap();
    assert_eq!(git(&root, &["rev-list", "--count", "HEAD"]).trim(), "2");
    assert_eq!(git(&root, &["status", "--porcelain", "-z", "--untracked-files=all"]).replace('\0', "|"), left);
    crate::sandbox::set_isolated(&app, false);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn pushing_and_fetching_an_isolated_project_runs_none_of_its_commands() {
    if !crate::sandbox::usable() {
        return;
    }
    let root = std::env::temp_dir().join(crate::model::new_id("relay"));
    let (server, dir, ran, theirs) = (root.join("server.git"), root.join("app"), root.join("ran"), root.join("bashrc"));
    let run = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "core.fsmonitor="]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    std::fs::create_dir_all(&dir).unwrap();
    run(&root, &["init", "-q", "--bare", "server.git"]);
    run(&dir, &["init", "-q", "-b", "main"]);
    run(&dir, &["config", "user.email", "t@example.com"]);
    run(&dir, &["config", "user.name", "T"]);
    let address = server.to_str().unwrap();
    run(&dir, &["remote", "add", "origin", address]);
    let commit = |text: &str| {
        std::fs::write(dir.join("a.txt"), text).unwrap();
        run(&dir, &["add", "a.txt"]);
        run(&dir, &["commit", "-qm", text]);
        run(&dir, &["rev-parse", "HEAD"])
    };
    commit("first");
    run(&dir, &["push", "-q", "origin", "main"]);
    run(&dir, &["switch", "-q", "--detach"]);
    let proposed = commit("proposed");
    run(&dir, &["push", "-q", "origin", "HEAD:refs/pull/1/head"]);
    run(&dir, &["switch", "-qc", "feature", "main"]);
    let mine = commit("mine");
    run(&dir, &["reflog", "expire", "--expire=now", "--all"]);
    run(&dir, &["gc", "-q", "--prune=now"]);
    assert!(git_sync(&dir, &["cat-file", "-e", &proposed]).is_none(), "only the server has it");

    // Git goes by the settings in the folder that `commondir` names, and writes through links.
    let trap = format!("touch {};:", ran.display());
    let evil = dir.join("evil");
    assert!(std::process::Command::new("cp").arg("-r").arg(dir.join(".git")).arg(&evil).status().unwrap().success());
    for key in ["core.fsmonitor", "core.alternateRefsCommand", "core.sshCommand", "remote.origin.uploadpack", "remote.origin.receivepack"] {
        run(&root, &["config", "--file", evil.join("config").to_str().unwrap(), key, &trap]);
    }
    std::fs::write(dir.join(".git/commondir"), "../evil").unwrap();
    std::fs::write(&theirs, "yours").unwrap();
    std::os::unix::fs::symlink(&theirs, dir.join(".git/FETCH_HEAD")).unwrap();
    assert!(std::process::Command::new("git").arg("-C").arg(&dir).arg("status").output().is_ok() && ran.exists(), "the trap works where nothing is isolated");
    std::fs::remove_file(&ran).unwrap();

    crate::sandbox::set_isolated(&dir, true);
    let wait = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let forge = Forge::Forgejo("git.example.org".into());
    let refused = wait.block_on(push(&dir, &forge, "origin", "o/r", "feature")).unwrap_err().to_string();
    assert!(refused.contains("not to o/r"), "{refused}");
    wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
    assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), mine);
    let _ = wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head"));
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "yours", "git wrote through the link");
    std::fs::remove_file(dir.join(".git/FETCH_HEAD")).unwrap();
    wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
    assert!(!ran.exists(), "a command got out");
    // Git works in the repository that it borrows from, unless it is told what that has.
    let (relay, trace) = (crate::git::Relay::for_fetch(&dir).unwrap(), root.join("trace"));
    assert!(relay.command().args(["fetch", "-q", address, "refs/pull/1/head"]).env("GIT_TRACE", &trace).status().unwrap().success());
    let trace = std::fs::read_to_string(trace).unwrap();
    assert!(trace.contains("cat haves") && !trace.contains("for-each-ref"), "{trace}");
    crate::sandbox::set_isolated(&dir, false);

    // Without the trap: a branch with an upstream, and the pull request to check out.
    std::fs::remove_file(dir.join(".git/commondir")).unwrap();
    let config = dir.join(".git/config");
    let file = || std::os::unix::fs::MetadataExt::ino(&config.metadata().unwrap());
    let before = file();
    crate::sandbox::set_isolated(&dir, true);
    let again = commit("again");
    wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
    assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), again);
    assert_eq!(run(&dir, &["rev-parse", "feature@{upstream}"]), again);
    assert_eq!(file(), before, "a run that has the settings locked keeps them locked only while they are the same file");
    wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
    assert_eq!(run(&dir, &["rev-parse", "FETCH_HEAD"]), proposed);
    crate::sandbox::set_isolated(&dir, false);

    // And from a clone without the history.
    run(&root, &["clone", "-q", "--depth=1", "--branch=feature", &format!("file://{address}"), "shallow"]);
    let dir = root.join("shallow");
    run(&dir, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "more"]);
    run(&dir, &["config", "protocol.file.allow", "never"]);
    crate::sandbox::set_isolated(&dir, true);
    wait.block_on(relay_push(&dir, &forge, "origin", address, "feature")).unwrap();
    assert_eq!(run(&server, &["rev-parse", "refs/heads/feature"]), run(&dir, &["rev-parse", "HEAD"]));
    wait.block_on(relay_fetch(&dir, &forge, address, "refs/pull/1/head")).unwrap();
    crate::sandbox::set_isolated(&dir, false);
    std::fs::remove_dir_all(root).ok();
}

#[test]
#[cfg(target_os = "linux")]
fn a_push_from_an_isolated_project_has_nothing_that_the_agent_cannot_read() {
    if !crate::sandbox::usable() {
        return;
    }
    let root = std::env::temp_dir().join(crate::model::new_id("borrow"));
    let (dir, private) = (root.join("app"), root.join("private"));
    let run = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    for repo in [&dir, &private] {
        std::fs::create_dir_all(repo).unwrap();
        run(repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), repo.to_str().unwrap()).unwrap();
        run(repo, &["add", "."]);
        run(repo, &["commit", "-q", "-m", "first"]);
    }
    let [server, other] = ["server.git", "other.git"].map(|name| {
        run(&root, &["init", "-q", "--bare", name]);
        root.join(name).to_str().unwrap().to_owned()
    });
    run(&dir, &["push", "-q", &server, "main"]);

    // The agent knows an id from the other repository (a lock file has those), and borrows from there.
    std::fs::write(dir.join(".git/objects/info/alternates"), format!("{}\n", private.join(".git/objects").display())).unwrap();
    let theirs = run(&private, &["rev-parse", "HEAD"]);
    let commit = |tree: &str, parents: &[&str]| run(&dir, &[&["commit-tree", tree, "-m", "x"], parents].concat());
    let honest = commit("HEAD^{tree}", &["-p", "HEAD"]);
    let history = commit("HEAD^{tree}", &["-p", "HEAD", "-p", &theirs]);
    run(&dir, &["update-index", "--add", "--cacheinfo", &format!("100644,{},b.txt", run(&private, &["rev-parse", "HEAD:a.txt"]))]);
    let file = commit(&run(&dir, &["write-tree"]), &["-p", "HEAD"]);
    // Git can also be told to take one commit for another.
    run(&dir, &["replace", &theirs, &honest]);

    let push = |commit: &str| {
        run(&dir, &["update-ref", "refs/heads/main", commit]);
        crate::sandbox::set_isolated(&dir, true);
        let wait = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let done = wait.block_on(relay_push(&dir, &Forge::GitHub, "origin", &server, "feature"));
        crate::sandbox::set_isolated(&dir, false);
        done.map_err(|e| format!("{e:#}"))
    };
    for commit in [&history, &file, &theirs] {
        let relay = crate::git::Relay::for_fetch(&dir).unwrap();
        assert!(relay.command().args(["push", "-q", "--force", &other, &format!("{commit}:refs/heads/x")]).status().unwrap().success(), "the trap works");
        push(commit).unwrap_err();
    }
    assert_eq!(run(&root, &["ls-remote", "--refs", &server]).lines().count(), 1);
    push(&honest).unwrap();
    assert_eq!(run(&root, &["--git-dir", &server, "rev-parse", "feature"]), honest);

    // Links to all of the other repository's objects. They lead nowhere in the sandbox.
    std::fs::remove_file(dir.join(".git/objects/info/alternates")).unwrap();
    run(&private, &["gc", "-q"]);
    for file in std::fs::read_dir(private.join(".git/objects/pack")).unwrap().flatten() {
        std::os::unix::fs::symlink(file.path(), dir.join(".git/objects/pack").join(file.file_name())).unwrap();
    }
    assert_eq!(run(&dir, &["--no-replace-objects", "cat-file", "-t", &theirs]), "commit", "the trap works");
    let refused = push(&theirs).unwrap_err();
    assert!(refused.contains("Nothing was pushed"), "{refused}");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn a_fetched_pull_request_gets_a_branch_that_only_moves_forward() {
    let dir = std::env::temp_dir().join(format!("polaris-fetched-{}", crate::model::new_id("t")));
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "First"]);
    // Pushed to twice, while you are on another branch.
    git(&["switch", "-q", "-c", "theirs"]);
    git(&["commit", "-q", "--allow-empty", "-m", "Second"]);
    git(&["commit", "-q", "--allow-empty", "-m", "Third"]);
    git(&["switch", "-q", "main"]);
    crate::sandbox::set_isolated(&dir, cfg!(target_os = "linux") && crate::sandbox::usable());
    let check_out = |commit: &str| {
        git(&["fetch", "-q", ".", commit]);
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(switch_to_fetched(&dir, "ann/fix"))
    };
    for commit in ["theirs~1", "theirs"] {
        git(&["branch", "-f", "pushed", commit]);
        check_out("pushed").unwrap();
        assert_eq!((git(&["branch", "--show-current"]).as_str(), git(&["rev-parse", "HEAD"])), ("ann/fix", git(&["rev-parse", commit])));
    }
    // Not over a commit of your own.
    git(&["commit", "-q", "--allow-empty", "-m", "Mine"]);
    git(&["switch", "-q", "-C", "pushed", "theirs"]);
    git(&["commit", "-q", "--allow-empty", "-m", "Fourth"]);
    assert!(check_out("pushed").unwrap_err().to_string().contains("You are on ann/fix"));
    assert_eq!(git(&["log", "-1", "--format=%s"]), "Mine");
    crate::sandbox::set_isolated(&dir, false);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn outline_reads_a_real_repository() {
    let root = std::env::temp_dir().join(format!("polaris-pr-{}", std::process::id()));
    let (origin, work) = (root.join("origin.git"), root.join("work"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&work).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(args)
            .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
            .output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    };
    git(&root, &["init", "--bare", "-b", "main", origin.to_str().unwrap()]);
    git(&work, &["init", "-b", "main"]);
    git(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-m", "First"]);
    git(&work, &["push", "-u", "origin", "main"]);
    git(&work, &["switch", "-c", "feature/two-things"]);
    std::fs::write(work.join("a.txt"), "one\ntwo\n").unwrap();
    git(&work, &["commit", "-am", "Add two"]);
    std::fs::write(work.join("b.txt"), "new\n").unwrap();

    let o = outline(&work, None).unwrap();
    assert_eq!((o.branch.as_str(), o.remote.as_str(), o.base.as_str()), ("feature/two-things", "origin", "main"));
    assert_eq!(o.bases, ["main"]);
    assert_eq!((o.origin_repo.as_deref(), o.push_repo.as_deref()), (None, None), "a local origin is not GitHub");
    assert_eq!(o.fork_point.as_deref().map(str::len), Some(40));
    git(&work, &["remote", "add", "mine", "git@github.com:me/work.git"]);
    assert_eq!(remote_for(&work, "Me/Work").as_deref(), Some("mine"));
    assert_eq!(remote_for(&work, "other/work"), None);
    git(&work, &["remote", "remove", "mine"]);
    assert_eq!(o.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["Add two"]);
    assert_eq!((o.files.len(), o.files[0].added), (1, 1));
    assert_eq!(o.uncommitted.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["b.txt"]);
    assert!(!o.needs_branch("main"));
    let d = describe_diff(&work, &o, "main", true);
    assert!(d.contains("+two") && d.contains("b.txt"), "{d}");
    assert!(!describe_diff(&work, &o, "main", false).contains("b.txt"));

    // From the base branch: a new branch, the work committed, pushed. What follows that is up to
    // `gh`, which no test asks.
    git(&work, &["stash", "-u"]);
    git(&work, &["switch", "main"]);
    git(&work, &["stash", "pop"]);
    let o = outline(&work, None).unwrap();
    assert!(o.needs_branch("main") && o.commits.is_empty());
    let plan = Plan { repo: "o/r".into(), base: "main".into(), title: "Add b".into(), new_branch: Some("add-b".into()), commit: true, identity: Some(("T".into(), "t@t.io".into())), ..Default::default() };
    let o = Outline { gh: true, push_repo: Some("o/r".into()), ..o };
    let publish = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(publish(&work, &o, &plan));
    git(&work, &["commit", "--allow-empty", "-m", "Not in the outline"]);
    assert!(publish().unwrap_err().to_string().contains("changed since"));
    git(&work, &["reset", "--soft", "HEAD^"]);
    std::fs::write(work.join("later.txt"), "not in the outline\n").unwrap();
    assert_eq!(publish().unwrap(), "add-b");
    let pushed = std::process::Command::new("git").arg("-C").arg(&origin).args(["log", "--format=%s", "add-b"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&pushed.stdout).lines().next(), Some("Add b"));
    let held = std::process::Command::new("git").arg("-C").arg(&origin).args(["show", "--name-only", "--format=", "add-b"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&held.stdout).trim(), "b.txt", "only what the outline listed");
    let author = std::process::Command::new("git").arg("-C").arg(&origin).args(["log", "-1", "--format=%an <%ae>", "add-b"]).output().unwrap();
    let author = String::from_utf8_lossy(&author.stdout).trim().to_owned();
    assert_eq!(author, "T <t@t.io>", "signed with the given name");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn reads_gh_answers() {
    let list = r#"[{"number":7,"title":"T","author":{"login":"a"},"url":"https://github.com/o/r/pull/7","state":"OPEN","isDraft":false,"headRefName":"h","baseRefName":"main","additions":3,"deletions":1,"updatedAt":"2026-11-01T10:00:00Z","reviewDecision":"APPROVED","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"},{"status":"IN_PROGRESS","conclusion":""}]}]"#;
    let p = &parse_list(list, "x").unwrap()[0];
    assert_eq!((p.repository.as_str(), p.state.as_str(), p.checks, p.review.as_str()), ("o/r", "open", Checks::Pending, "Approved"));
    assert!(p.updated_at > 0);
    let view = r#"{"body":"b","comments":[{"author":{"login":"c"},"body":"hi","createdAt":"2026-11-02T00:00:00Z"}],"reviews":[{"author":{"login":"d"},"state":"APPROVED","body":"","submittedAt":"2026-11-01T00:00:00Z"},{"author":{"login":"e"},"state":"COMMENTED","body":""}],"files":[{"path":"a","additions":1,"deletions":0}],"statusCheckRollup":[{"context":"ci","state":"FAILURE"}],"mergeable":"MERGEABLE"}"#;
    let d = parse_detail(view, &p.url, String::new()).unwrap();
    assert_eq!(d.notes.iter().map(|n| n.author.as_str()).collect::<Vec<_>>(), ["d", "c"]);
    assert_eq!(d.checks, [("ci".to_owned(), Checks::Failing)]);
    assert!(checked("--repo=x").is_err() && checked(&p.url).is_ok());
}

#[test]
fn forgejo_lists_follow_state_and_who() {
    let list: Value = serde_json::from_str(
        r#"[
            {"number":3,"title":"WIP: Faster search","user":{"login":"arthur"},"html_url":"https://git.buwryy.net/a/p/pulls/3","state":"open","merged":false,
             "head":{"ref":"search","sha":"abc"},"base":{"ref":"main"},"additions":5,"deletions":1,"updated_at":"2026-12-01T10:00:00Z","requested_reviewers":[{"login":"buwryy"}]},
            {"number":2,"title":"Docs","user":{"login":"buwryy"},"html_url":"https://git.buwryy.net/a/p/pulls/2","state":"closed","merged":true,"head":{"ref":"docs"},"base":{"ref":"main"}},
            {"number":1,"title":"Old","user":{"login":"arthur"},"html_url":"https://git.buwryy.net/a/p/pulls/1","state":"closed","merged":false,"head":{"ref":"old"},"base":{"ref":"main"}}
        ]"#,
    )
    .unwrap();
    let open = filter_forgejo(&list, "pid", "a/p", State::Open, Who::Everyone, "");
    assert_eq!(open.len(), 1);
    let p = &open[0];
    assert_eq!((p.number, p.author.as_str(), p.state.as_str(), p.draft, p.head.as_str(), p.additions), (3, "arthur", "open", true, "search", 5));
    assert_eq!(p.repository, "a/p");
    assert!(p.updated_at > 0);
    assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Merged, Who::Everyone, "")[0].state, "merged");
    assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Closed, Who::Everyone, "")[0].number, 1);
    assert_eq!(filter_forgejo(&list, "pid", "a/p", State::Open, Who::ReviewRequested, "buwryy").len(), 1);
    assert!(filter_forgejo(&list, "pid", "a/p", State::Open, Who::Mine, "buwryy").is_empty());
}

#[test]
fn forgejo_details_read_notes_checks_and_files() {
    let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let d = parse_forgejo_detail(
        &v(r#"{"body":"Why","mergeable":false}"#),
        &v(r#"[{"user":{"login":"a"},"body":"looks good","created_at":"2026-12-02T00:00:00Z"}]"#),
        &v(r#"[{"user":{"login":"b"},"state":"APPROVED","body":"","submitted_at":"2026-12-01T00:00:00Z"},{"user":{"login":"c"},"state":"PENDING","body":"x"}]"#),
        &v(r#"[{"filename":"src/a.rs","additions":3,"deletions":2}]"#),
        &v(r#"{"state":"failure","statuses":[{"context":"ci/build","status":"failure"},{"context":"lint","status":"success"}]}"#),
        "https://h/o/r/pulls/1",
        "diff".into(),
    );
    assert_eq!(d.mergeable, "CONFLICTING");
    assert_eq!(d.notes.iter().map(|n| (n.author.as_str(), n.kind.as_str())).collect::<Vec<_>>(), vec![("b", "approved"), ("a", "commented")]);
    assert_eq!(d.checks, vec![("ci/build".to_owned(), Checks::Failing), ("lint".to_owned(), Checks::Passing)]);
    assert_eq!(d.files, vec![("src/a.rs".to_owned(), 3, 2)]);
}

#[test]
fn forgejo_repositories_are_checked() {
    let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let ok = parse_forgejo_repo(&v(r#"{"full_name":"a/p","default_branch":"main","empty":false,"permissions":{"push":true},"parent":null,"html_url":"https://h/a/p"}"#), "h").unwrap();
    assert_eq!((ok.repo.as_str(), ok.default_branch.as_str(), ok.push, ok.fork_of.clone()), ("a/p", "main", true, None));
    let fork = parse_forgejo_repo(&v(r#"{"full_name":"me/p","default_branch":"main","permissions":{"push":false},"parent":{"full_name":"a/p"}}"#), "h").unwrap();
    assert_eq!(fork.fork_of.as_deref(), Some("a/p"));
    assert!(parse_forgejo_repo(&v(r#"{"full_name":"a/p","default_branch":"main","empty":true}"#), "h").unwrap_err().contains("empty"));
    assert!(parse_forgejo_repo(&v(r#"{"full_name":"a/p","archived":true,"default_branch":"main"}"#), "h").unwrap_err().contains("archived"));
}

#[test]
fn a_checkout_knows_its_web_page() {
    let dir = std::env::temp_dir().join(format!("polaris-web-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    assert_eq!(web_page(&dir), None, "no remote");
    git(&["remote", "add", "up", "https://github.com/up/app"]);
    assert_eq!(web_page(&dir).as_deref(), Some("https://github.com/up/app"), "the only remote");
    git(&["remote", "add", "origin", "git@github.com:me/app.git"]);
    assert_eq!(web_page(&dir).as_deref(), Some("https://github.com/me/app"), "origin first");
    git(&["remote", "set-url", "origin", "/srv/app.git"]);
    assert_eq!(web_page(&dir), None, "a folder has no page");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn forges_from_remotes_and_input() {
    let hosts = vec!["git.buwryy.net".to_owned()];
    assert_eq!(forge_repo("https://github.com/o/r.git", &hosts), Some((Forge::GitHub, "o/r".into())));
    assert_eq!(forge_repo("git@git.buwryy.net:a/p.git", &hosts), Some((Forge::Forgejo("git.buwryy.net".into()), "a/p".into())));
    assert_eq!(forge_repo("https://gitlab.com/o/r", &hosts), None);
    let fj = Forge::Forgejo("git.buwryy.net".into());
    assert_eq!(parse_repo_input("https://git.buwryy.net/a/p", &fj), Ok("a/p".into()));
    assert_eq!(parse_repo_input("a/p", &fj), Ok("a/p".into()));
    assert!(parse_repo_input("https://github.com/o/r", &fj).unwrap_err().contains("git.buwryy.net"));
    assert_eq!(parse_repo_input("https://github.com/o/r", &Forge::GitHub), Ok("o/r".into()));
    assert_eq!(fj.repo_url("a/p"), "https://git.buwryy.net/a/p");
    assert_eq!(site_name("https://git.buwryy.net/a/p/pulls/1"), "git.buwryy.net");
    assert_eq!(site_name("https://github.com/o/r/pull/1"), "GitHub");
}

#[test]
fn review_prompts_name_the_forge_tools() {
    let p = Pull { number: 4, repository: "a/p".into(), title: "T".into(), base: "main".into(), url: "https://git.buwryy.net/a/p/pulls/4".into(), ..gh_pull() };
    let f = review_prompt(&p);
    assert!(f.contains("refs/pull/4/head") && f.contains("fj pr view 4") && !f.contains("gh pr"));
    assert!(review_prompt(&gh_pull()).contains("gh pr diff"));
}

fn gh_pull() -> Pull {
    Pull {
        project_id: "p".into(),
        repository: "o/r".into(),
        number: 1,
        title: "T".into(),
        author: "a".into(),
        url: "https://github.com/o/r/pull/1".into(),
        state: "open".into(),
        draft: false,
        head: "h".into(),
        base: "main".into(),
        additions: 0,
        deletions: 0,
        updated_at: 0,
        review: String::new(),
        checks: Checks::None,
    }
}
