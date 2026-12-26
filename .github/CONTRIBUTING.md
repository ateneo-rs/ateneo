# Contributing to Ateneo

Thank you for your interest in contributing!
¡Gracias por tu interés en colaborar! Puedes escribir en español o en inglés.

## Developer Certificate of Origin (DCO)

Ateneo uses the [Developer Certificate of Origin](https://developercertificate.org/).
By adding a `Signed-off-by` line to your commits, you certify that you wrote
the code or otherwise have the right to submit it under the project's license
(AGPL-3.0-or-later).

Sign off every commit with the `-s` flag:

    git commit -s -m "feat: describe your change"

This adds a line like this to the commit message:

    Signed-off-by: Your Name <your.email@example.com>

Pull requests with unsigned commits cannot be merged.

### Forgot to sign off?

Fix the last commit:

    git commit --amend -s --no-edit
    git push --force-with-lease

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org/):
`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`.

## License headers

Every new source file must start with:

    // SPDX-FileCopyrightText: 2026 Your Name
    // SPDX-License-Identifier: AGPL-3.0-or-later

Use the comment syntax of each language (`#` in TOML, YAML and shell, `--` in SQL).

## Checks

CI runs these on every push and pull request. You can run them locally first:

    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    docker compose -f compose.dev.yml up -d
    cargo test --workspace --locked
    bash scripts/check-spdx.sh
    bash scripts/check-commits.sh origin/main..HEAD

On Windows, run the scripts in `scripts/` from Git Bash, not from PowerShell: there `bash` opens WSL instead of Git Bash.

CI also runs `cargo deny check` with the rules in `deny.toml`.

## Unsafe code

`unsafe` is denied in the whole workspace (`unsafe_code = "deny"` in
`Cargo.toml`). The only exceptions are the calls to the Windows API in
`crates/ateneo/src/terminal/windows.rs`, `crates/ateneo-core/src/config/acl.rs`
and the `sonda_modo_de_consola` probe in `crates/ateneo/tests/consola.rs`.
Each one has `#[expect(unsafe_code, reason = "...")]`, so the build fails
when an exception is no longer needed.

Do not add new `unsafe` code. Prefer a safe, maintained library; if there is
none, explain why in the pull request and add an `expect` with its `reason`
only to that code.

## Panics

`unwrap()`, `expect()` and indexing or slicing with `[]` are denied outside
tests (`unwrap_used`, `expect_used` and `indexing_slicing` in
`[workspace.lints.clippy]`). Use `?`, `get` or an API that cannot fail.

Tests may use them: `clippy.toml` allows them in `#[cfg(test)]` modules and
`#[test]` functions, and each crate in `tests/` starts with
`#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]`
for its helper functions. Add that line to every new crate in `tests/`.

The only exception in `src` is the `expect` in `hmac_sha256`
(`crates/ateneo-core/src/auth/keys.rs`), which has
`#[expect(clippy::expect_used, reason = "...")]`. Add a new exception only
for a call that cannot fail, in the same way.

## Number conversions

Numeric `as` casts are denied, also in tests, when they can lose data or
when `From` works (`cast_possible_truncation`, `cast_possible_wrap`,
`cast_sign_loss`, `cast_precision_loss` and `cast_lossless` in
`[workspace.lints.clippy]`). Use `From` when the value always fits and
`TryFrom` when it may not. When only the bits matter, as in Windows error
codes, use `cast_signed` or `cast_unsigned`.

There are no exceptions today. If one is needed, add
`#[expect(clippy::..., reason = "...")]` only to that code.

## Pedantic lints

The `pedantic` group of clippy is on as `warn`, also for tests. CI runs
clippy with `-D warnings`, so a pedantic warning fails there. The lints
above stay in `deny`.

Five lints of the group are off in `[workspace.lints.clippy]`:

- `missing_errors_doc` and `missing_panics_doc` ask for doc comments, and
  the code has no comments.
- `must_use_candidate` asks for `#[must_use]` on almost every public
  function.
- `assert_is_empty` makes the assertions harder to read.
- `too_many_lines` sets an arbitrary limit of 100 lines.

Fix the code when clippy reports a pedantic lint. If the code is right as
it is, add `#[expect(clippy::..., reason = "...")]` only to that code. Do
not turn off another lint for the whole workspace without the
maintainer's approval.

## Dependencies

Before adding a new dependency, explain why it is needed and check that it
is maintained and that its license is compatible with AGPL-3.0-or-later
(`cargo deny check` checks the license in CI). Maintained means: released in
the last year, or stable and from a recognized team or organization, with an
active repository and no open security advisories.

Dev-only dependencies (`[dev-dependencies]`) can be more flexible, because
they do not reach the binary. A little-known library that solves something
can be used as a reference for how it works, but not as a dependency, unless
the maintainer approves it.

## Security

Never report security vulnerabilities in public issues.
See [SECURITY.md](SECURITY.md).

## Code of Conduct

By participating, you agree to follow our [Code of Conduct](CODE_OF_CONDUCT.md).