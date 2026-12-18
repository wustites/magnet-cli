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

One-time setup on crates.io (crate must already exist; `magnet-cli` does):

1. Open <https://crates.io/crates/magnet-cli/settings> → **Trusted Publishing**
   and add a GitHub Actions publisher with exactly:
   - Owner: `wustites`
   - Repository: `magnet-cli`
   - Workflow filename: `publish.yml`
   - Environment: `publish`
2. Merge the workflow change, then confirm with a tag push. The
   `workflow_dispatch` dry run does not exercise the token exchange, so the
   first real tag publish is the verification.
3. After one successful trusted publish, delete the old GitHub secret
   `CRATES_API_TOKEN` (and any manually created crates.io API tokens), and
   enable “require trusted publishing” on the crate if that setting is
   offered. Until step 1 is done, the publish step fails at the token
   exchange — configure crates.io *before* the first relying tag.
