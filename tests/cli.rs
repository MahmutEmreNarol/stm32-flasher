use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "stm32-flasher-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let path = directory.join(name);
        fs::write(&path, bytes).unwrap();
        Self(path)
    }
    fn run(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_stm32-flasher"))
            .arg(command)
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn plan_and_dry_run_work_without_usb_and_create_no_backup() {
    let file = Fixture::new("firmware.bin", &[0x42; 8]);
    let plan = file.run("plan", &[]);
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    assert!(String::from_utf8_lossy(&plan.stdout).contains("0x08000008"));
    let dry = file.run("flash", &["--dry-run"]);
    assert!(dry.status.success());
    assert_eq!(fs::read_dir(file.0.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn refuses_flash_without_confirmation_before_usb_access() {
    let file = Fixture::new("firmware.bin", &[0; 4]);
    let result = file.run("flash", &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--yes"));
}

#[test]
fn rejects_empty_wrong_format_and_out_of_range_images() {
    for (filename, bytes) in [
        ("empty.bin", &[][..]),
        ("firmware.elf", &[0x7f, b'E', b'L', b'F'][..]),
    ] {
        let file = Fixture::new(filename, bytes);
        assert!(!file.run("plan", &[]).status.success());
    }
    let file = Fixture::new("firmware.bin", &[0; 8]);
    assert!(!file
        .run("plan", &["--address", "0x080FFFFC"])
        .status
        .success());
    assert!(!file.run("plan", &["--address", "garbage"]).status.success());
    assert!(!file
        .run("plan", &["--address", "0x08000001"])
        .status
        .success());
}

#[test]
fn refuses_overwriting_backup_before_usb_access() {
    let file = Fixture::new("firmware.bin", &[0; 4]);
    let result = file.run("flash", &["--yes", "--backup", file.0.to_str().unwrap()]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("zaten var"));
    assert_eq!(fs::read(&file.0).unwrap(), vec![0; 4]);
}
