# Installing and releasing DaxParse

Download the release bundle from [GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases).
Python wheels can also be [promoted separately to PyPI](#pypi-trusted-publishing).
**v0.6.0 and earlier are GitHub-only.** A GitHub release does not imply
PyPI or [crates.io availability](#rust-package-migration). There is no npm registry publication.
Choose a published tag. The commands below use
Bash (Git Bash on Windows), GitHub CLI and a fresh download directory.

```sh
tag=v0.6.0
v=${tag#v}
mkdir downloads && cd downloads
gh release download "$tag" --repo savoy9/DaxParse-RS
sha256sum --check SHA256SUMS   # macOS: shasum -a 256 -c SHA256SUMS
```

Check the complete set before selecting one package. For v0.6.0, expect
eight packages: one Rust crate, one WASM tarball, three wheels and three
standalone CLI archives, plus `SHA256SUMS`. Checksums detect damage,
not a compromised release account. For a dry run, extract the `release-vX.Y.Z`
Actions artifact here instead and set `v` to its version.

## Platform policy

The release matrix targets the following hosts. These are build and smoke-test
targets, not a claim that a particular run passed. Check the Distribution run
for the selected revision. The `.crate` and `.tgz` are platform-independent;
wheels and standalone CLI archives vary by host.

| Runner | Architecture | Standard CPython 3.9+ wheel suffix |
|---|---|---|
| Ubuntu 24.04 | x86-64, glibc 2.28+ | `cp39-abi3-manylinux_2_28_x86_64.whl` |
| macOS 15 | Apple silicon, macOS 11+ | `cp39-abi3-macosx_11_0_arm64.whl` |
| Windows Server 2025 | x64 | `cp39-abi3-win_amd64.whl` |

ABI and deployment tags describe compatibility, not a test of every OS or
interpreter version. CI uses CPython 3.13, Node 22 and headless Google Chrome.
There are no planned wheels here for musl, older glibc, Linux/Windows ARM,
Intel Macs, 32-bit systems, PyPy or free-threaded CPython. Other Rust targets,
JS runtimes and browsers are not covered by this matrix.

**Historical v0.1.1 and v0.2.0** have Windows x64 and Linux x86-64 **glibc 2.34+**
wheels only. Neither has a macOS wheel. This workflow does not replace old assets.
v0.3.0 added the current wheel matrix. CLI archives start at v0.4.0.

## Consume the downloads

### Standalone CLI

Choose one CLI archive from the verified downloads. Each contains `LICENSE`
and `daxparse` (`daxparse.exe` on Windows). The Linux CLI is built on
Ubuntu 24.04, not in the manylinux wheel environment. Do not assume the
wheel's glibc baseline for the executable. The Windows CLI statically links
the MSVC runtime and needs no separate Visual C++ Redistributable.

```sh
host=x86_64-unknown-linux-gnu   # Linux x86-64
# host=aarch64-apple-darwin    # Apple silicon macOS
# host=x86_64-pc-windows-msvc  # Windows x64 (Git Bash)
dir="daxparse-$v-$host"
tar -xzf "$dir.tar.gz"
"./$dir/daxparse" --help
"./$dir/daxparse" check -e 'SUM(Sales[Amount])'
```

Add the extracted directory to `PATH` for the [CLI examples](cli.md).
Alternatively, install from the tag with an edition 2024 Rust toolchain:
`cargo install --locked --git https://github.com/savoy9/DaxParse-RS.git --tag "$tag" daxparse`.

### Libraries

**Cargo** requires an edition 2024 Rust toolchain. Extract the crate beside the
consumer's `Cargo.toml` and reference the directory, not the compressed file.
For example, from `downloads`:

```sh
cargo new --bin consumer
tar -xzf "dax-core-$v.crate" -C consumer
(
  cd consumer
  core="dax-core-$v"
  if [[ -d "daxparse-core-$v" ]]; then core="daxparse-core-$v"; fi
  cargo add --path "$core" --offline
  cargo build --locked --offline
)
```

Keep the extracted dependency with the project and commit the consumer lockfile.
For a v0.6.0 source dependency instead, use
`dax-core = { git = "https://github.com/savoy9/DaxParse-RS.git", tag = "v0.6.0" }`
in `[dependencies]`. CI tests the extracted archive path, not a future remote tag.

#### Rust package migration

Through v0.6.1, use the old Git package names (`dax-core`, `dax-analysis`,
`dax-format`, `dax-editor`). Starting with the planned v0.6.2 release, Git
and crates.io use the same new names. The GitHub asset is still called
`dax-core-$v.crate`, but its root directory becomes `daxparse-core-$v`.
It contains only the dependency-free core.

**Only after all four crates are published**, a consumer can use:

```toml
[dependencies]
daxparse-core = "0.6.2"
daxparse-analysis = "0.6.2"
daxparse-format = "0.6.2"
daxparse-editor = "0.6.2"
```

Omit unused libraries. The Rust imports remain `dax_core`, `dax_analysis`,
`dax_format` and `dax_editor`. To keep an old Cargo key, use e.g.
`dax-core = { package = "daxparse-core", version = "0.6.2" }` instead.
For Git, once tagged, use e.g.
`daxparse-core = { git = "https://github.com/savoy9/DaxParse-RS.git", tag = "v0.6.2" }`
and the same Git URL and tag for every other DaxParse dependency, including
`dax-arrow` if needed. Arrow is not on the registry.

Use compatible requirements as above and update the libraries together.
The published siblings pin core and analysis to their own exact version so
Cargo cannot mix revisions of the hidden adapter types. Switch all workspace
members together. Git, path and registry copies produce
distinct `Document` and `ParseArena` types even at identical versions.
Check `cargo tree -d` and the lockfile for old names or mixed sources, then
commit the refreshed lockfile. Internal adapter features are not supported API.

#### Other bindings

**npm** installs the actual tarball without a Rust compiler or build scripts.
From an adjacent JS project:

```sh
npm install --ignore-scripts "../downloads/daxparse-wasm-$v.tgz"
node --input-type=module -e "import { init, validate } from '@daxparse/wasm'; await init(); console.log(validate('[x]'))"
```

For a browser build, import `@daxparse/wasm/wasm` as binary bytes and pass
them to `await init(bytes)`. The [production smoke test](../packages/dax-wasm/test/bundle.mjs)
uses esbuild's binary loader and runs the minified ESM in Chrome.

**Python**: for versions already promoted to PyPI, see
[pip and uv installation](../crates/dax-py/README.md#install).
For GitHub downloads, `uv pip install` or `python -m pip install` installs
one matching wheel without Rust. In `downloads`, choose
**one** suffix and install into a new virtual environment:

```sh
suffix=win_amd64                        # Windows x64
# suffix=manylinux_2_34_x86_64          # Linux v0.1.1 and v0.2.0
# suffix=manylinux_2_28_x86_64          # Linux since v0.3.0
# suffix=macosx_11_0_arm64              # Apple silicon since v0.3.0
uv venv --python 3.13
uv pip install --no-index "./dax_parse-$v-cp39-abi3-$suffix.whl"
uv run --no-project python -I -c "import dax_parse as d; print(d.validate('[x]'))"
```

Only batch APIs need `uv pip install 'pyarrow>=16'`. Without a matching wheel,
try a source build on standard CPython with a native Rust toolchain and linker.
From a checkout of the selected revision, with the desired Python active:

```sh
uvx --from maturin==1.12.6 maturin build --manifest-path crates/dax-py/Cargo.toml \
  --locked --release -i python --out target/wheels
uv pip install target/wheels/dax_parse-*.whl
```

Use an empty output directory and a fresh environment. Development manifests
can carry older version numbers; record the Git revision for builds from source.
Older tags such as v0.1.1 use a parent-relative
license path rejected by recent maturin; use the matching prebuilt wheel or
the project-local license metadata from this revision. Source builds on other
platforms are best effort, not a workaround for unsupported Python ABIs.

## Maintainer procedure

1. Start a dedicated release branch at the reviewed `main` commit. Compare the
   previous release tag with its merge base with `main`. Carry forward release-only
   fixes and migration guidance without reverting newer work.
   Update every workspace package (including `daxparse` and the internal
   `dax-diagnostics`), the standalone downstream WASM example and its
   exact core requirement, all four `[workspace.dependencies]` versions
   (retain the `=` on core and analysis),
   their Cargo lockfiles, and the WASM npm package and
   lockfile. The core archive remains dependency-free. Leave the separate
   [cookbook](../examples/cookbook/README.md) pinned to its published release
   until deliberately retargeting it.
   Python derives its version from `dax-py`. Keep packaged `LICENSE`
   copies identical to the root MIT text. Keep the crate's four fixture TSVs
   and their license in sync with `fixtures/` so extracted crate tests work
   offline. Run `python3 tools/release/verify.py`
   with Python 3.11+ to check versions. Only `vMAJOR.MINOR.PATCH` is accepted.
   Refresh the README release notes and check the summary and link used for
   publication. Link to the corresponding "Changes since" section on the tag.
2. Run [Distribution](../.github/workflows/distribution.yml) on a branch with
   `publish_tag` empty. On PRs, `assemble` verifies the Linux and Windows
   wheels and CLI archives with the shared crate and WASM tarball from Linux.
   macOS is advisory and does not block PR assembly. PRs produce no release bundle.
   Main pushes, `v*` tag pushes and empty dispatches are full dry runs. The
   workflow compares the public pinned .NET oracle with both Rust replay
   streams, runs locked native and downstream builds, packs all bindings and
   installs them in a temporary directory on each OS. It checks the
   [source-build signatures](source-signatures.md) against the new tarball and
   wheel; refresh with `python docs/generate_signatures.py --source assets`
   after building both in `assets`. No private corpus is needed. Full
   release assembly requires Linux, Windows **and** macOS. Inspect all
   eight packages and verify `SHA256SUMS` before proceeding.
3. Before tagging, verify `v*` tags cannot be updated or deleted, with no
   bypass. Check for conflicting tags, releases (including drafts) and
   unexpected branch movement. The `github-release` environment must allow only `v*` tags and
   require manual approval by `@savoy9`, with administrator bypass disabled.
   The solo maintainer may approve their own run; automation must never
   approve it. These are repository settings, **not** created by YAML.
   Tag the exact reviewed commit that passed the full dry run. Run the
   same workflow on that tag with `publish_tag` set to the exact tag name
   (for example, `gh workflow run distribution.yml --ref "$tag" -f publish_tag="$tag"`).
   This is a new build. Review **that run's** assembled artifact before approving
   the environment. If required reviewer protection is missing, stop:
   the typed dispatch alone is not approval.
4. Only the publish job has write access. It rechecks checksums and the remote
   tag commit, serializes publishes per tag, rejects existing releases including
   drafts and uses `gh release create --verify-tag` without overwrite flags.
   If an upload fails, inspect any partial draft manually. Never replace an
   existing published version; fix the cause and cut a new version.

For a local one-host check, put exactly four fresh packages in `assets`:
the crate, WASM tarball, host wheel and matching CLI archive. Run
`python tools/release/verify.py --platform windows assets` (or `linux`/`macos`)
then `bash tools/release/smoke.sh assets` after `npm ci` in `packages/dax-wasm`.
The smoke test needs Chrome, Node 22, Cargo, Python 3.13 and uv. For a complete
set, start with just the eight packages and run `python tools/release/verify.py assets`
once to create `SHA256SUMS`.

## First crates.io publication

This is a **separate manual owner action**, not part of Distribution or PyPI.
Do not publish development versions from `main`. The first candidate is
v0.6.2 on a dedicated release commit. Only the following four packages are
eligible, in this order: `daxparse-core`, `daxparse-analysis`, `daxparse-format`,
`daxparse-editor`. Analysis and format need core; editor needs core and analysis.

1. Before tagging, on the reviewed release commit, run the full maintainer
   procedure above. Distribution uses Cargo's multi-package staging registry
   to build the real archives before any name exists. Rehearse locally with
   current stable Cargo, a clean checkout and Python 3.13:

   ```sh
   python tools/release/verify.py --tag v0.6.2
   cargo test --locked --workspace
   cargo package --locked -p daxparse-core -p daxparse-analysis -p daxparse-format -p daxparse-editor
   python tools/release/check_rust.py target/package
   ```

   The offline consumer patches only those four archives, checks the resolved
   graph, and exercises one shared document including the internal arena reader.
   Inspect the normalized manifests and files. Checkout-only corpus tests are
   intentionally excluded; Cargo may warn about skipping those targets.
   A source replacement can prevent Cargo from resolving the temporary registry;
   stop if staging fails. Do not substitute unverified registry packages.
2. The authorized owner must [sign in with GitHub and verify email](https://doc.rust-lang.org/cargo/reference/publishing.html#before-your-first-publish).
   Check ownership and both hyphen and underscore spellings for each name
   on crates.io immediately before release. A 404 is not a reservation.
   Stop on conflict or uncertain authority; never upload placeholders.
   [Trusted Publishing](https://crates.io/docs/trusted-publishing) requires
   an existing crate. For first uploads the owner needs a short-lived token
   scoped to publishing new crates. Keep it private and out of CI and chat.
3. Wait for the protected tag, successful full checks, approved GitHub Release
   and explicit human approval for crates.io. From a clean checkout of the
   verified tag, repeat the rehearsal. For **one package at a time**, the owner
   runs `cargo publish --locked --registry crates-io --dry-run -p NAME`,
   inspects the result, then uses the same command without `--dry-run` only
   if approved. Wait for indexing and verify the owner, version and registry
   checksum against the uploaded archive before proceeding. On error or rate
   limit, inspect the index and wait; never blindly retry. Versions are immutable.
4. After all four are indexed, rerun the [compatibility consumer](../tools/release/consumer.rs)
   with the registry dependencies above, without patches or Git dependencies.
   For this check only, enable the internal `_bindings` feature on `daxparse-analysis`.
   Revoke the bootstrap token,
   confirm owners and review any future trusted publisher setup separately.

## PyPI Trusted Publishing

This is an **optional second approval after GitHub publication**. Only the
three `dax-parse` wheels above are eligible. No rebuild, source distribution,
API token, crates.io or npm publication. Do not dispatch until the owners
have verified the settings below; this repository does not provision them.

### One-time owner setup

1. A GitHub administrator must ensure the reviewed
   [pypi.yml](../.github/workflows/pypi.yml) is on the default branch (needed
   for dispatch) **and** in the release tag. Protect workflow changes and
   restrict creation of `v*` tags to trusted maintainers using a separate
   rule. Verify that updates and deletions are prohibited without bypass.
   As an administrator, run `gh api repos/savoy9/DaxParse-RS/rulesets/30400908`
   and confirm `bypass_actors` is present and empty. The workflow checks
   this active `refs/tags/v*` ruleset and pins its reviewed `updated_at`
   (UTC) because read-only API responses can omit bypass actors and
   `github.ref_protected` can misreport tags. If the policy changes, review
   it again and update the pin **before tagging**. Review the tagged workflow,
   action pins and release tooling before approving anything.
2. In **Settings > Environments**, create a separate `pypi` environment.
   Require `@savoy9` as the sole reviewer, disable administrator bypass,
   and select **Selected branches and tags** with exactly one **Tag** rule
   `v*` and no branch rules. Permit self-review only if the solo maintainer
   needs to dispatch and approve. No automation may approve. No environment
   secrets are needed. Confirm the policy in GitHub; if review protection
   is unavailable, stop. Do not alter `github-release`.
3. The authorized PyPI owner needs a verified account with 2FA. Check
   [name normalization](https://packaging.python.org/en/latest/specifications/name-normalization/)
   (`dax-parse`, `dax_parse` and `dax.parse` collide), project ownership
   and any organization permissions. A JSON 404 does **not** prove availability
   or ownership. Stop on a conflict or unclear authority.
   For a new project use **Account settings > Publishing > Add a new pending
   publisher > GitHub** ([pending publisher guide](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/)).
   A pending publisher does not reserve the name; first use creates the
   project and converts the publisher. For an existing project you control,
   use **Your projects > Manage > Publishing > GitHub**
   ([existing project guide](https://docs.pypi.org/trusted-publishers/adding-a-publisher/)).
   Enter exactly:

   | PyPI field | Value |
   |---|---|
   | Project (new only) | `dax-parse` |
   | Owner | `savoy9` |
   | Repository name | `DaxParse-RS` |
   | Workflow name | `pypi.yml` (filename only) |
   | Environment name | `pypi` (do not leave blank) |

   Do not share this publisher identity with other projects. Recheck it
   before dispatch. See PyPI's [OIDC workflow](https://docs.pypi.org/trusted-publishers/using-a-publisher/)
   and [security model](https://docs.pypi.org/trusted-publishers/security-model/).

### Promote and verify

1. Complete the GitHub procedure above. Check the stable release, tag commit,
   Distribution **publish** run and absence of this version on PyPI. Use the
   `release-vX.Y.Z` artifact from that exact run, **not** a dry run or a
   digest obtained solely from mutable release assets. Keep the reviewed
   artifact for comparison. In Bash, set `tag` and `run` to the published
   tag and Distribution run ID, and use a fresh directory:

   ```sh
   repo=savoy9/DaxParse-RS
   gh run download "$run" --repo "$repo" -n "release-$tag" -D reviewed
   (cd reviewed && sha256sum --strict --check SHA256SUMS)
   digest=$(sha256sum reviewed/SHA256SUMS | cut -d' ' -f1)
   gh workflow run pypi.yml --repo "$repo" --ref "$tag" \
     -f publish_tag="$tag" -f manifest_sha256="$digest"
   ```

2. Before manually approving `pypi`, compare the run's SHA, tag and three
   wheel hashes in its summary with the reviewed artifact. The read-only job
   checks all nine asset names and GitHub digests against the approved
   manifest, downloads only that manifest and the three wheels by asset ID,
   checks their bytes and inspects the wheels against the tagged source.
   The isolated publishing job rechecks the remote tag, environment, release
   identity and staged inventory and hashes. It has no checkout or build.
   Only this job can request an OIDC token. PyPA uploads with metadata
   validation and attestations enabled. If a check fails, do not bypass it.
3. After publication, verify the owner, publisher, rendered README, links
   and attestations on PyPI. Compare the **entire** file list and digests
   for this version (exactly three wheels) with the approved manifest:

   ```sh
   v=${tag#v}
   curl -fsS "https://pypi.org/pypi/dax-parse/$v/json" -o pypi.json
   jq -er '.urls[] | "\(.digests.sha256)  \(.filename)"' pypi.json | LC_ALL=C sort > uploaded
   grep '\.whl$' reviewed/SHA256SUMS | LC_ALL=C sort > expected
   diff -u expected uploaded
   ```

   On supported hosts, install `dax-parse==$v` in a clean environment using
   pip and `dax-parse[arrow]==$v` in another using uv from PyPI or a verified
   mirror. Run the [scalar and Arrow examples](../crates/dax-py/README.md).
   If publication fails or is partial, inspect PyPI and the run manually.
   Do not skip existing files, overwrite, delete and re-upload, or blindly
   retry. Fix the cause and cut a new version for a partial release.
