use super::*;

#[test]
fn isolated_child_is_assigned_and_reaped_without_external_tools() {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .arg("--list")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut guard = ChildGuard::spawn(&mut command).unwrap();
    assert!(guard.child.wait().unwrap().success());
    guard.shutdown();
    assert!(guard.child.try_wait().unwrap().is_some());
    guard.shutdown();
}

#[cfg(windows)]
#[test]
fn windows_verbatim_path_matches_process_image_path() {
    let identity = ProcessIdentity {
        pid: std::process::id() + 1000,
        start_time: 1,
        current_user: true,
        exe: Some(std::path::PathBuf::from(
            r"C:\Apps\Antigravity\Antigravity.exe",
        )),
        command: vec![],
        runtime_hint: RuntimeHint::Unknown,
    };
    assert_eq!(
        classify(
            &identity,
            Some(std::path::Path::new(
                r"\\?\C:\Apps\Antigravity\Antigravity.exe"
            )),
            None
        ),
        Some(ProcessKind::App)
    );
}
fn fixture_paths() -> AppPaths {
    AppPaths {
        home: "/fixture/home".into(),
        binary: Some("/fixture/Antigravity/antigravity".into()),
        language_server: Some("/fixture/Antigravity/resources/bin/language_server".into()),
        user_data: "/fixture/Antigravity/data".into(),
        gemini: "/fixture/gemini".into(),
    }
}

fn process_fixture(offset: u32, parent: Option<u32>) -> ProcessSnapshot {
    ProcessSnapshot {
        identity: ProcessIdentity {
            pid: std::process::id() + offset,
            start_time: 100,
            exe: fixture_paths().binary,
            command: vec![
                "/fixture/Antigravity/antigravity".into(),
                "--import".into(),
                "file:///fixture/loader.mjs".into(),
            ],
            current_user: true,
            runtime_hint: RuntimeHint::Unknown,
        },
        parent,
        name: "Antigravity.exe".into(),
        user_known: true,
    }
}

fn node_host_fixture(offset: u32, parent: Option<u32>) -> ProcessSnapshot {
    let mut process = process_fixture(offset, parent);
    process.identity.runtime_hint = RuntimeHint::ElectronRunAsNode;
    process
}

fn worker_fixture(offset: u32, parent: Option<u32>) -> ProcessSnapshot {
    let mut process = process_fixture(offset, parent);
    process.identity.exe = Some("/fixture/tools/worker".into());
    process.identity.command = vec!["worker".into()];
    process.name = "worker".into();
    process
}

fn fixture_kind(process: &ProcessSnapshot) -> Option<ProcessKind> {
    let paths = fixture_paths();
    classify(
        &process.identity,
        paths.binary.as_deref(),
        paths.language_server.as_deref(),
    )
}

#[test]
fn only_unambiguous_explicit_electron_node_marker_is_proof() {
    assert_eq!(
        runtime_hint(&["ELECTRON_RUN_AS_NODE=1".into()]),
        RuntimeHint::ElectronRunAsNode
    );
    for entries in [
        vec![],
        vec!["PATH=/fixture/tools"],
        vec!["ELECTRON_RUN_AS_NODE="],
        vec!["ELECTRON_RUN_AS_NODE=0"],
        vec!["ELECTRON_RUN_AS_NODE=true"],
        vec!["ELECTRON_RUN_AS_NODE=1 "],
        vec!["NOT_ELECTRON_RUN_AS_NODE=1"],
        vec!["ELECTRON_RUN_AS_NODE=1", "ELECTRON_RUN_AS_NODE=0"],
        vec!["ELECTRON_RUN_AS_NODE=1", "ELECTRON_RUN_AS_NODE=1"],
    ] {
        let environment: Vec<_> = entries.into_iter().map(OsString::from).collect();
        assert_eq!(runtime_hint(&environment), RuntimeHint::Unknown);
    }
    assert_eq!(
        runtime_hint(&["electron_run_as_node=1".into()]),
        if cfg!(windows) {
            RuntimeHint::ElectronRunAsNode
        } else {
            RuntimeHint::Unknown
        }
    );
}

#[test]
fn verified_node_host_is_not_an_ide_even_without_import() {
    let mut helper = node_host_fixture(1001, None);
    assert_eq!(fixture_kind(&helper), None);
    helper.identity.command.truncate(1);
    assert_eq!(fixture_kind(&helper), None);
}

#[test]
fn import_without_positive_runtime_proof_remains_an_ide() {
    let mut process = process_fixture(1001, None);
    // Okunamayan environment ve okunup işaret bulunamaması aynı fail-closed sonucu verir.
    for environment in [vec![], vec!["PATH=/fixture/tools".into()]] {
        process.identity.runtime_hint = runtime_hint(&environment);
        assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
    }
    process.identity.command.truncate(1);
    assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
}

#[test]
fn incomplete_metadata_never_grants_a_node_host_exemption() {
    let mut process = node_host_fixture(1001, None);
    process.identity.command.clear();
    assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
    process = node_host_fixture(1001, None);
    process.identity.start_time = 0;
    assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
    process.identity.exe = None;
    assert_eq!(fixture_kind(&process), None);
    assert!(scan_snapshot(&[process], &fixture_paths()).is_err());
}

#[test]
fn electron_renderer_gpu_and_utility_stay_protected_with_runtime_marker() {
    for args in [
        vec!["--type=renderer"],
        vec!["--type=gpu-process"],
        vec![
            "--type=utility",
            "--utility-sub-type=node.mojom.NodeService",
        ],
        vec!["--type", "renderer"],
        vec!["--type="],
        vec!["--type"],
    ] {
        let mut process = node_host_fixture(1001, None);
        process
            .identity
            .command
            .extend(args.into_iter().map(OsString::from));
        assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
        assert_eq!(
            scan_snapshot(&[process], &fixture_paths()).unwrap().len(),
            1
        );
    }
}

#[test]
fn language_server_exe_and_marker_rules_precede_node_host_exemption() {
    let paths = fixture_paths();
    let mut process = node_host_fixture(1001, None);
    process.identity.exe = paths.language_server.clone();
    assert_eq!(fixture_kind(&process), Some(ProcessKind::LanguageServer));
    // Yanlış bir app override'ı aynı exe'yi gösterse de LS sınıfı kaybolmamalı.
    assert_eq!(
        classify(
            &process.identity,
            paths.language_server.as_deref(),
            paths.language_server.as_deref(),
        ),
        Some(ProcessKind::LanguageServer)
    );
    process.identity.exe = Some("/fixture/other/language_server_windows_x64.exe".into());
    for flag in ["--override_ide_name", "--app_data_dir"] {
        process.identity.command = vec![flag.into(), "antigravity".into()];
        assert_eq!(fixture_kind(&process), Some(ProcessKind::LanguageServer));
    }
    process.identity.command = vec!["--override_ide_name=other".into()];
    assert_eq!(fixture_kind(&process), None);
}

#[test]
fn node_marker_does_not_bypass_user_path_or_isolated_helper_guards() {
    let paths = fixture_paths();
    let mut process = node_host_fixture(1001, None);
    process.identity.current_user = false;
    assert_eq!(fixture_kind(&process), None);
    assert!(!node_host_candidate(
        &process.identity,
        paths.binary.as_deref(),
        paths.language_server.as_deref(),
    ));
    assert!(scan_snapshot(&[process], &paths).unwrap().is_empty());

    let mut process = node_host_fixture(1001, None);
    process.identity.exe = Some("/fixture/other/antigravity".into());
    assert_eq!(fixture_kind(&process), None);
    assert!(scan_snapshot(&[process], &paths).is_err());

    for directory in ["/fixture/aio-probe-test", "/fixture/aio-login-test"] {
        let mut process = node_host_fixture(1001, None);
        process
            .identity
            .command
            .extend(["--user-data-dir".into(), directory.into()]);
        assert_eq!(fixture_kind(&process), None);
        assert!(scan_snapshot(&[process], &paths).unwrap().is_empty());
    }
    let mut own = node_host_fixture(1001, None);
    own.identity.pid = std::process::id();
    assert_eq!(fixture_kind(&own), None);
}

#[test]
fn scan_exempts_verified_node_hosts_without_hiding_real_sessions() {
    let paths = fixture_paths();
    assert!(
        scan_snapshot(&[node_host_fixture(1001, None)], &paths)
            .unwrap()
            .is_empty()
    );
    let mut ls = node_host_fixture(1002, None);
    ls.identity.exe = paths.language_server.clone();
    let found = scan_snapshot(&[node_host_fixture(1001, None), ls], &paths).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, ProcessKind::LanguageServer);
    assert_eq!(found[0].identity.pid, std::process::id() + 1002);
}

#[test]
fn scan_unverified_guard_exempts_only_verified_node_hosts() {
    let paths = fixture_paths();
    let mut missing_owner = node_host_fixture(1001, None);
    missing_owner.identity.current_user = false;
    missing_owner.user_known = false;
    assert!(scan_snapshot(&[missing_owner], &paths).is_err());

    let mut missing_exe = node_host_fixture(1001, None);
    missing_exe.identity.exe = None;
    assert!(scan_snapshot(&[missing_exe], &paths).is_err());

    let mut wrong_installation = node_host_fixture(1001, None);
    wrong_installation.identity.exe = Some("/fixture/unverified/antigravity".into());
    assert!(scan_snapshot(&[wrong_installation], &paths).is_err());

    let mut marker_only = worker_fixture(1001, None);
    marker_only.identity.runtime_hint = RuntimeHint::ElectronRunAsNode;
    marker_only
        .identity
        .command
        .push("--app_data_dir=antigravity".into());
    assert!(scan_snapshot(&[marker_only], &paths).is_err());

    let unknown_runtime = process_fixture(1001, None);
    assert_eq!(scan_snapshot(&[unknown_runtime], &paths).unwrap().len(), 1);
}

#[test]
fn stop_selection_does_not_target_node_host_or_its_unrelated_subtree() {
    let paths = fixture_paths();
    let helper = node_host_fixture(1001, None);
    let child = worker_fixture(1002, Some(helper.identity.pid));
    let grandchild = worker_fixture(1003, Some(child.identity.pid));
    assert!(select_stop(&[grandchild, child, helper], &paths).is_empty());
}

#[test]
fn stop_descendant_expansion_stops_at_verified_node_hosts() {
    let paths = fixture_paths();
    let app = process_fixture(1001, None);
    let helper = node_host_fixture(1002, Some(app.identity.pid));
    let helper_child = worker_fixture(1003, Some(helper.identity.pid));
    let child = worker_fixture(1004, Some(app.identity.pid));
    let grandchild = worker_fixture(1005, Some(child.identity.pid));
    let mut foreign_child = worker_fixture(1006, Some(app.identity.pid));
    foreign_child.identity.current_user = false;
    let mut isolated_child = worker_fixture(1007, Some(app.identity.pid));
    isolated_child
        .identity
        .command
        .push("/fixture/aio-probe-test".into());
    let mut own = worker_fixture(1008, Some(app.identity.pid));
    own.identity.pid = std::process::id();
    let selected = select_stop(
        &[
            grandchild,
            helper_child,
            isolated_child,
            helper,
            child,
            foreign_child,
            own,
            app,
        ],
        &paths,
    );
    assert_eq!(
        selected.iter().map(|id| id.pid).collect::<Vec<_>>(),
        [1001, 1004, 1005].map(|offset| std::process::id() + offset)
    );
}

#[test]
fn stop_selection_keeps_real_renderer_and_ls_under_a_node_host() {
    let paths = fixture_paths();
    let helper = node_host_fixture(1001, None);
    let mut renderer = node_host_fixture(1002, Some(helper.identity.pid));
    renderer.identity.command.push("--type=renderer".into());
    let mut ls = node_host_fixture(1003, Some(helper.identity.pid));
    ls.identity.exe = paths.language_server.clone();
    let selected = select_stop(&[helper, renderer, ls], &paths);
    assert_eq!(
        selected.iter().map(|id| id.pid).collect::<Vec<_>>(),
        [1002, 1003].map(|offset| std::process::id() + offset)
    );
}

#[test]
fn stop_selection_keeps_import_and_windowless_ide_without_node_proof() {
    let paths = fixture_paths();
    let app = process_fixture(1001, None);
    let child = worker_fixture(1002, Some(app.identity.pid));
    assert_eq!(select_stop(&[app, child], &paths).len(), 2);
    let mut windowless = process_fixture(1003, None);
    windowless.identity.command.truncate(1);
    assert_eq!(select_stop(&[windowless], &paths).len(), 1);
}

#[test]
fn primary_stop_targets_exclude_auxiliary_children_and_node_hosts() {
    let paths = fixture_paths();
    let app = process_fixture(1001, None);
    let mut ls = process_fixture(1002, Some(app.identity.pid));
    ls.identity.exe = paths.language_server.clone();
    let cmd_wrapper = worker_fixture(1003, Some(ls.identity.pid));
    let sidecar = node_host_fixture(1004, Some(cmd_wrapper.identity.pid));
    let mcp_node = worker_fixture(1005, Some(ls.identity.pid));
    let primary = primary_stop_targets(&[app, ls, cmd_wrapper, sidecar, mcp_node], &paths);
    assert_eq!(
        primary.iter().map(|id| id.pid).collect::<Vec<_>>(),
        [1001, 1002].map(|offset| std::process::id() + offset)
    );
}

#[test]
fn scan_retries_transient_terminating_process_and_still_fails_on_persistent_unverified() {
    let paths = fixture_paths();
    let make_exiting = || {
        let mut exiting = node_host_fixture(1001, None);
        exiting.identity.exe = None;
        exiting.identity.current_user = false;
        exiting.user_known = false;
        exiting
    };

    let mut calls = 0;
    let transient = scan_with_retry(&paths, 4, Duration::ZERO, || {
        calls += 1;
        if calls < 3 {
            Ok(vec![make_exiting()])
        } else {
            Ok(vec![])
        }
    })
    .unwrap();
    assert!(transient.is_empty());
    assert_eq!(calls, 3);

    let mut persistent_calls = 0;
    let err = scan_with_retry(&paths, 3, Duration::ZERO, || {
        persistent_calls += 1;
        Ok(vec![make_exiting()])
    })
    .err()
    .expect("persistent unverified process must fail");
    assert!(err.is::<UnverifiedProcess>());
    assert_eq!(persistent_calls, 3);
}

#[test]
fn runtime_identity_revalidation_rejects_reused_pid_or_changed_metadata() {
    let expected = process_fixture(1001, None).identity;
    assert!(same_identity(&expected, &expected));
    let mut actual = expected.clone();
    actual.pid += 1;
    assert!(!same_identity(&expected, &actual));
    let mut actual = expected.clone();
    actual.start_time += 1;
    assert!(!same_identity(&expected, &actual));
    let mut actual = expected.clone();
    actual.exe = Some("/fixture/other/antigravity".into());
    assert!(!same_identity(&expected, &actual));
    let mut actual = expected.clone();
    actual.current_user = false;
    assert!(!same_identity(&expected, &actual));
}

#[test]
fn runtime_proof_requires_matching_read_and_post_read_snapshots() {
    let expected = process_fixture(1001, None).identity;
    let proof = RuntimeHint::ElectronRunAsNode;
    assert_eq!(
        bind_runtime_hint(&expected, &expected, &expected, proof),
        proof
    );
    for field in 0..5 {
        let mut changed = expected.clone();
        match field {
            0 => changed.pid += 1,
            1 => changed.start_time += 1,
            2 => changed.exe = Some("/fixture/other/antigravity".into()),
            3 => changed.current_user = false,
            _ => changed.command.push("--type=renderer".into()),
        }
        assert_eq!(
            bind_runtime_hint(&expected, &changed, &expected, proof),
            RuntimeHint::Unknown
        );
        assert_eq!(
            bind_runtime_hint(&expected, &expected, &changed, proof),
            RuntimeHint::Unknown
        );
    }
}

#[cfg(windows)]
#[test]
fn unreadable_unicode_command_cannot_grant_a_node_host_exemption() {
    use std::os::windows::ffi::OsStringExt;
    let mut process = node_host_fixture(1001, None);
    process
        .identity
        .command
        .push(OsString::from_wide(&[0xd800]));
    assert_eq!(fixture_kind(&process), Some(ProcessKind::App));
    assert_eq!(
        runtime_hint(&[OsString::from_wide(&[0xd800])]),
        RuntimeHint::Unknown
    );
}

#[test]
fn listener_port_belongs_to_the_requested_process() {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let discovered = listening_ports(std::process::id()).unwrap();
    assert!(
        discovered.contains(&port),
        "Kendi loopback dinleme portu bulunamadı: {discovered:?}"
    );
}
