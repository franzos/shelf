//! Retire placed files: delete the destination, drop the placement row,
//! and tombstone the content so planning never places it again.
//!
//! The file is deleted before the state write. A crash in between leaves a
//! placement whose file is gone; retiring the same path again finishes the
//! job because a missing file counts as deleted.

use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::config::Profile;
use crate::error::{Error, Result};
use crate::state::{OutputRoot, PlacementRow, RunCounts, RunId, State};

#[derive(Debug, Default)]
#[non_exhaustive]
pub struct RetireReport {
    pub retired: u64,
    pub failed: u64,
    /// `None` on a dry run.
    pub run_id: Option<RunId>,
}

/// Retire each of `paths`. Per-path problems are reported on `err` and
/// counted in [`RetireReport::failed`]; only state errors abort.
pub fn retire<W: Write, E: Write>(
    state: &mut State,
    profile_name: &str,
    profile: &Profile,
    paths: &[PathBuf],
    dry_run: bool,
    out: &mut W,
    err: &mut E,
) -> Result<RetireReport> {
    let roots = OutputRoot::from_outputs(&profile.outputs);
    let mut report = RetireReport::default();
    if !dry_run {
        report.run_id = Some(state.open_retire_run(profile_name, false)?);
    }

    let mut seen = HashSet::new();
    for path in paths {
        if !seen.insert(path) {
            continue;
        }
        let placement = match state.placement_by_dest(path, &roots) {
            Ok(Some(p)) => p,
            Ok(None) => {
                writeln!(err, "unknown\t{}", path.display()).map_err(io_stderr)?;
                report.failed += 1;
                continue;
            }
            Err(e @ Error::AmbiguousPlacement { .. }) => {
                write_error(err, path, &e.to_string())?;
                report.failed += 1;
                continue;
            }
            Err(e) => return Err(e),
        };

        if placement.op_mode.as_deref() == Some("move") && !placement.source_path.exists() {
            writeln!(err, "refused\t{}\tonly copy", path.display()).map_err(io_stderr)?;
            report.failed += 1;
            continue;
        }

        let Some(run_id) = report.run_id else {
            write_line(out, "would retire", &placement)?;
            report.retired += 1;
            continue;
        };

        if let Err(e) = remove_dest(&placement.dest_path) {
            write_error(err, path, &e.to_string())?;
            report.failed += 1;
            continue;
        }
        match state.retire_placement(run_id, &placement) {
            Ok(true) => {
                write_line(out, "retire", &placement)?;
                report.retired += 1;
            }
            Ok(false) => {
                write_error(err, path, "placement row already removed")?;
                report.failed += 1;
            }
            Err(e) => {
                // The file is already deleted; record what happened before aborting.
                let _ = write_error(err, path, &e.to_string());
                report.failed += 1;
                let _ = finish(state, &report);
                return Err(e);
            }
        }
    }

    finish(state, &report)?;
    Ok(report)
}

fn finish(state: &mut State, report: &RetireReport) -> Result<()> {
    let Some(run_id) = report.run_id else {
        return Ok(());
    };
    let counts = RunCounts {
        retired: report.retired,
        failed: report.failed,
        ..RunCounts::default()
    };
    state.finish_run(run_id, &counts)
}

fn remove_dest(dest: &Path) -> std::io::Result<()> {
    match fs::remove_file(dest) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn write_line<W: Write>(out: &mut W, verb: &str, p: &PlacementRow) -> Result<()> {
    writeln!(
        out,
        "{verb}\t{}\t{}\tsrc={}",
        p.output_name,
        p.dest_path.display(),
        p.source_path.display()
    )
    .map_err(|source| Error::Io {
        path: PathBuf::from("<stdout>"),
        source,
    })
}

fn write_error<E: Write>(err: &mut E, path: &Path, reason: &str) -> Result<()> {
    writeln!(err, "error\t{}\t{reason}", path.display()).map_err(io_stderr)
}

fn io_stderr(source: std::io::Error) -> Error {
    Error::Io {
        path: PathBuf::from("<stderr>"),
        source,
    }
}
