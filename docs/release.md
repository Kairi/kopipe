# Release steps

These steps publish v1.3.0 from the branch `release/v1.3.0`. For another version, change the number.

1. Check that the branch has the same version in `Cargo.toml`, `Cargo.lock`, `manifest.json`, `omarchy/plugin/manifest.json` and `omarchy/PKGBUILD`. Write the date in `CHANGELOG.md` as `## [1.3.0] - YYYY-MM-DD`.
2. Run the tests and the CI on the branch.

   ```sh
   python3 scripts/test-fast.py
   gh workflow run ci.yml --ref release/v1.3.0
   ```

3. Merge it into `main` after the CI has passed. This publishes the website at once, so do the next step right away.

   ```sh
   git checkout main && git merge --no-ff release/v1.3.0 && git push origin main
   ```

4. Tag the merge. The tag starts `release.yml`, which builds the five archives and publishes the release.

   ```sh
   git tag v1.3.0 && git push origin v1.3.0
   gh run watch "$(gh run list --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')"
   ```

5. Put the changelog section of this version into the release notes.

   ```sh
   awk '/^## \[1.3.0\]/{on=1;next} /^## \[/{on=0} on' CHANGELOG.md | gh release edit v1.3.0 --notes-file -
   ```

6. Check that the release has ten files, five archives and their checksums. Then install it on a computer that has v1.2.0 and check history, pins, snippets and the Vault.

If a build fails, delete the tag with `git push --delete origin v1.3.0` and `git tag -d v1.3.0`, fix the problem on `main` and tag again. If the release is out and has a serious defect, mark v1.2.0 as the latest one with `gh release edit v1.2.0 --latest`. The installers then offer v1.2.0. People whose Vault key moved into the OS Keyring should stay on v1.3.0 or restore `vault.key`, because v1.2.0 only reads that file.
