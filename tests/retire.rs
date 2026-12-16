//! Integration tests for `shelf retire`.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;
use rusqlite::Connection;
use tempfile::TempDir;

fn jpeg(seed: u8) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend(std::iter::repeat_n(seed, 32));
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    bytes
}

struct Fixture {
    _tmp: TempDir,
    config_dir: PathBuf,
    input: PathBuf,
    output: PathBuf,
    state_db: PathBuf,
}

impl Fixture {
    fn new(mode: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("config");
        let input = tmp.path().join("in");
        let output = tmp.path().join("out");
        let state_db = tmp.path().join("state").join("photos.db");
        fs::create_dir_all(&config_dir).unwrap();
        fs::create_dir_all(&input).unwrap();
        let toml = format!(
            r#"
inputs = ["{input}"]

[filters]
include = ["*.jpg"]

[kinds]
photo = ["jpg"]

[metadata]
date_sources = ["mtime"]

[state]
database = "{state_db}"

[[output]]
name = "library"
path = "{output}"
mode = "{mode}"
directory = "{{yyyy}}"
filename  = "{{yyyy}}-{{mm}}-{{dd}}_{{seq:05}}"
"#,
            input = input.display(),
            output = output.display(),
            state_db = state_db.display(),
        );
        fs::write(config_dir.join("photos.toml"), toml).unwrap();
        Self {
            _tmp: tmp,
            config_dir,
            input,
            output,
            state_db,
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("shelf").expect("binary `shelf` not found");
        c.env("SHELF_CONFIG_DIR", &self.config_dir);
        c
    }

    fn stage_and_run(&self, names: &[&str]) {
        for (i, n) in names.iter().enumerate() {
            fs::write(self.input.join(n), jpeg(u8::try_from(i).unwrap() + 1)).unwrap();
        }
        self.cmd().args(["run", "photos"]).assert().success();
    }

    fn dest_of(&self, name: &str) -> PathBuf {
        let src = self.input.join(name);
        let dest: String = self
            .conn()
            .query_row(
                "SELECT p.dest_path FROM placements p JOIN files f ON p.file_id = f.id \
                 WHERE f.source_path = ?1",
                [src.to_string_lossy()],
                |r| r.get(0),
            )
            .unwrap();
        PathBuf::from(dest)
    }

    fn conn(&self) -> Connection {
        Connection::open(&self.state_db).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn retire(&self, paths: &[&Path]) -> assert_cmd::assert::Assert {
        self.cmd()
            .args(["retire", "photos", "--"])
            .args(paths)
            .assert()
    }
}

fn placed_files(root: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect()
}

#[test]
fn retire_removes_file_and_placement_and_run_skips_it() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg", "b.jpg"]);
    let src = fx.input.join("a.jpg");
    let src_bytes = fs::read(&src).unwrap();
    let dest = fx.dest_of("a.jpg");

    fx.retire(&[&dest]).success().stdout(contains(format!(
        "retire\tlibrary\t{}\tsrc={}\n",
        dest.display(),
        src.display()
    )));

    assert!(!dest.exists());
    assert_eq!(fs::read(&src).unwrap(), src_bytes, "source untouched");
    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);

    fx.cmd()
        .args(["run", "photos", "--all"])
        .assert()
        .success()
        .stdout(contains(format!(
            "skip-retired\tlibrary\t{}\t",
            src.display()
        )));
    assert_eq!(placed_files(&fx.output), vec![fx.dest_of("b.jpg")]);
}

#[test]
fn unknown_path_exits_1_and_other_paths_are_still_retired() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");
    let unknown = fx.output.join("never-placed.jpg");

    fx.retire(&[&unknown, &dest])
        .code(1)
        .stderr(contains(format!("unknown\t{}\n", unknown.display())))
        .stderr(contains("retire: 1 retired, 1 failed"));

    assert!(!dest.exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);
}

#[test]
fn dry_run_changes_nothing() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");

    fx.cmd()
        .args(["retire", "photos", "--dry-run", "--"])
        .arg(&dest)
        .assert()
        .success()
        .stdout(contains(format!(
            "would retire\tlibrary\t{}\tsrc={}\n",
            dest.display(),
            fx.input.join("a.jpg").display()
        )));

    assert!(dest.exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 0);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM runs WHERE kind = 'retire'"),
        0
    );
}

#[test]
fn retire_succeeds_when_the_file_is_already_gone() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");
    fs::remove_file(&dest).unwrap();

    fx.retire(&[&dest]).success();

    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);
}

#[test]
fn runs_lists_the_retire_run_with_its_count_and_revert_refuses_it() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg", "b.jpg"]);
    let a = fx.dest_of("a.jpg");
    let b = fx.dest_of("b.jpg");
    fx.retire(&[&a, &b]).success();

    let run_id: i64 = fx
        .conn()
        .query_row("SELECT id FROM runs WHERE kind = 'retire'", [], |r| {
            r.get(0)
        })
        .unwrap();
    fx.cmd().args(["runs", "photos"]).assert().success().stdout(
        predicate::str::is_match(format!(
            r"(?m)^{run_id}\t[^\t]+\tphotos\tretire\t-\t0\t0\t0\t0\t\(none\)\t2$"
        ))
        .unwrap(),
    );

    fx.cmd()
        .args(["revert", "photos", &run_id.to_string()])
        .assert()
        .failure()
        .stderr(contains("is a retire run; refusing"));
}

#[test]
fn move_placement_without_source_is_refused_and_kept() {
    let fx = Fixture::new("move");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");
    assert!(!fx.input.join("a.jpg").exists());

    fx.retire(&[&dest]).code(1).stderr(contains(format!(
        "refused\t{}\tonly copy\n",
        dest.display()
    )));

    assert!(dest.exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 0);
}

#[test]
fn symlink_placement_retire_removes_the_link_and_keeps_the_source() {
    let fx = Fixture::new("symlink");
    fx.stage_and_run(&["a.jpg"]);
    let src = fx.input.join("a.jpg");
    let src_bytes = fs::read(&src).unwrap();
    let dest = fx.dest_of("a.jpg");
    assert!(
        fs::symlink_metadata(&dest)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    fx.retire(&[&dest]).success();

    assert!(fs::symlink_metadata(&dest).is_err(), "link removed");
    assert_eq!(fs::read(&src).unwrap(), src_bytes);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);
}

#[test]
fn hardlink_placement_retire_keeps_the_source() {
    let fx = Fixture::new("hardlink");
    fx.stage_and_run(&["a.jpg"]);
    let src = fx.input.join("a.jpg");
    let src_bytes = fs::read(&src).unwrap();
    let dest = fx.dest_of("a.jpg");

    fx.retire(&[&dest]).success();

    assert!(!dest.exists());
    assert_eq!(fs::read(&src).unwrap(), src_bytes);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);
}

#[test]
fn move_placement_with_source_present_retires_normally() {
    let fx = Fixture::new("move");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");
    let src = fx.input.join("a.jpg");
    fs::copy(&dest, &src).unwrap();

    fx.retire(&[&dest]).success();

    assert!(!dest.exists());
    assert!(src.exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 1);
}

#[test]
fn dry_run_reports_a_refusal_and_changes_nothing() {
    let fx = Fixture::new("move");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");

    fx.cmd()
        .args(["retire", "photos", "--dry-run", "--"])
        .arg(&dest)
        .assert()
        .code(1)
        .stdout(contains("would retire").not())
        .stderr(contains(format!(
            "refused\t{}\tonly copy\n",
            dest.display()
        )));

    assert!(dest.exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM placements"), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM retired"), 0);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM runs WHERE kind = 'retire'"),
        0
    );
}

#[test]
fn same_path_twice_retires_once() {
    let fx = Fixture::new("copy");
    fx.stage_and_run(&["a.jpg"]);
    let dest = fx.dest_of("a.jpg");

    fx.retire(&[&dest, &dest])
        .success()
        .stdout(contains("retire\t").count(1))
        .stderr(contains("unknown").not())
        .stderr(contains("retire: 1 retired, 0 failed"));
}
