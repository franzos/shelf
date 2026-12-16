# Changelog

## [0.1.3] - 2026-12-16

### Added
- `shelf retire` deletes placed files and never places them again.
- `[post_run]` command runs after `shelf run`.
- `content-mismatch` health check for files whose content doesn't match the extension.
- `retired` column in `shelf runs`.

### Changed
- `._*` (AppleDouble) and `.DS_Store` files are always excluded.
- Planning skips files whose content doesn't match the extension.
- `revert` refuses retire runs.

## [0.1.2] - 2026-05-24

### Added
- `--all` flag on `plan` and `run` to show every action and health entry.
- Phase spinner on stderr during long runs.

### Changed
- `plan` and `run` suppress `skip-duplicate`, `skip-conflict`, and
  `missing-date` by default; counts still appear in the summary.

### Fixed
- Missing `package.description` broke `cargo generate-rpm`.

## [0.1.1] - 2026-05-12

### Added
- `.deb` and `.rpm` packaging metadata for release builds.
