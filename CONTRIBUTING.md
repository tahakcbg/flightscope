# Commit guide

Use Conventional Commits 1.0 with a required scope. Keep each change reviewable and independently revertible. Include regression tests with fixes and update documentation when behaviour changes. Separate mechanical formatting from behaviour changes.

## Subject

Write `type(scope): imperative summary` in English. Use a lowercase action verb, one space after the colon and no final period. Stay within 72 printable ASCII characters including the prefix. Scopes are lowercase component names with optional digits and hyphens. Prefer core, viewer, cli, import, index, playback, charts, export, bench, repo.

```text
feat(playback): jump to the next telemetry gap
fix(viewer): break the trajectory at missing samples
test(index): check both boundaries of a gap
perf(charts): cache visible extrema by zoom level
```

Use `feat` for user-visible additions, `fix` for incorrect behaviour, `perf` for measured speed or memory improvements, and `refactor` for internal restructuring with unchanged behaviour. Use `test`, `docs`, `build`, `ci`, `style`, `chore` or `revert` for their respective changes. Reserve `style` for formatting. Identify the original commit in a revert body.

Add a body after one blank line when a constraint, trade-off or reproduction step would help a reviewer. For breaking changes use both `!` immediately before the colon and a `BREAKING CHANGE: ` footer explaining how to migrate. Reference real issues only. Avoid vague subjects such as "update files".

## Checks

From this project's Git root, first inspect `git config --get core.hooksPath` and any existing hooks. In a fresh repo with no custom hooks, run the following.

```sh
chmod +x .githooks/commit-msg
git config --local core.hooksPath .githooks
```

Inspect `git diff --cached` and run the relevant tests before committing. The hook checks message structure. Reviewers check meaning, evidence and scope. Run `sh scripts/check-commits` for the current branch history or `sh scripts/check-commits main..HEAD` for a branch range. GitHub Actions validates non-merge commits on pushes and pull requests. Use the same format for squash titles. Keep actual timestamps and attribution.
