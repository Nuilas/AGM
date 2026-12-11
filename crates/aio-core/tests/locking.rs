use aio_core::{State, Storage};
use fs4::fs_std::FileExt;
use std::{
    fs::OpenOptions,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn process_lock_child() {
    let Some(root) = std::env::var_os("AIO_TEST_LOCK_ROOT") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    std::fs::write(root.join("child-ready"), b"ready").unwrap();
    let storage = Storage::new(root).unwrap();
    storage.save_state(&State::default()).unwrap();
}
#[test]
fn different_process_cannot_mutate_while_lock_is_held() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::new(temp.path().join("aio")).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(storage.root().join("keyring.lock"))
        .unwrap();
    FileExt::lock_exclusive(&lock).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "process_lock_child", "--nocapture"])
        .env("AIO_TEST_LOCK_ROOT", storage.root())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !storage.root().join("child-ready").exists() {
        assert!(Instant::now() < deadline, "Alt test başlamadı.");
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(100));
    assert!(child.try_wait().unwrap().is_none());
    assert!(!storage.state_path().exists());
    FileExt::unlock(&lock).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Kilit bırakıldıktan sonra alt test tamamlanmadı.");
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(storage.state_path().is_file());
}
