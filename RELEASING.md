# Releasing

Releases are published from signed-off version tags on `main`.

1. Update `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md` to the same version.
2. Run the local release gate:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo test --locked --all-targets
   cargo audit
   cargo publish --locked --dry-run
   ```

3. Push the release commit and wait for every CI job to pass.
4. Create and push the matching tag, for example:

   ```bash
   git tag -a v0.2.0 -m "magnet-cli v0.2.0"
   git push origin v0.2.0
   ```

The tag workflow verifies that the tag matches `Cargo.toml`, publishes the crate,
and creates the GitHub release. Publishing to crates.io cannot be undone, so do
not move or reuse a released version tag.

## Trusted Publishing (crates.io)

Releases authenticate to crates.io with
[Trusted Publishing](https://crates.io/docs/trusted-publishing): the workflow
exchanges a short-lived GitHub OIDC token (job `environment: publish`,
`id-token: write`, via `rust-lang/crates-io-auth-action@v1`) and never uses a
long-lived `CRATES_API_TOKEN` secret.

Status: configured and **required** since the 0.4.0 release (2026-12-18).
The first trusted publish (0.4.0) succeeded, “Require trusted publishing for
all new versions” is enabled on the crate (API-token publishing is rejected),
and the old GitHub secret `CRATES_API_TOKEN` has been deleted. The
configuration a replacement would have to match exactly lives at
<https://crates.io/crates/magnet-cli/settings> → **Trusted Publishing**:

- Provider: GitHub Actions
- Owner: `wustites`
- Repository: `magnet-cli`
- Workflow filename: `publish.yml`
- Environment: `publish`

The `workflow_dispatch` dry run does not exercise the token exchange, so a
tag push remains the end-to-end verification for any future change to this
setup. If Trusted Publishing ever breaks, temporarily disable “Require
trusted publishing” on that settings page to restore API-token publishing,
fix the workflow, and re-enable it after a successful tag publish.
