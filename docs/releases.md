# Installing and releasing DaxParse

Packages come from [GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases),
not crates.io, npm or PyPI. Choose a published tag. The commands below use
Bash (Git Bash on Windows), GitHub CLI and a fresh download directory.

```sh
tag=v0.5.0
v=${tag#v}
mkdir downloads && cd downloads
gh release download "$tag" --repo savoy9/DaxParse-RS
sha256sum --check SHA256SUMS   # macOS: shasum -a 256 -c SHA256SUMS
```

Check the complete set before selecting one package. Checksums detect damage,
not a compromised release account. For a dry run, extract the `release-vX.Y.Z`
Actions artifact here instead and set `v` to its version.

## Platform policy

The **v0.5.0 Distribution workflow** targets the following hosts. These are build and smoke-test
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

Choose **one** archive from the verified downloads. Each contains `LICENSE`
and `daxparse` (`daxparse.exe` on Windows). The CLI uses the native runner
toolchain, **not** the manylinux wheel build. Linux targets Ubuntu 24.04
x86-64; do not assume the wheel's glibc baseline for this binary. The Windows
CLI statically links the MSVC runtime; it needs no separate redistributable.

```sh
host=x86_64-unknown-linux-gnu   # Linux x86-64
# host=aarch64-apple-darwin    # Apple silicon macOS
# host=x86_64-pc-windows-msvc  # Windows x64 (Git Bash)
dir="daxparse-$v-$host"
tar -xzf "$dir.tar.gz"
"./$dir/daxparse" --help       # first line: daxparse 0.5.0
"./$dir/daxparse" check -e 'SUM(Sales[Amount])'
```

Add the extracted directory to `PATH` for the [CLI examples](cli.md).
Alternatively, with an edition 2024 Rust toolchain, run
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
  cargo add --path "dax-core-$v" --offline
  cargo build --locked --offline
)
```

Keep the extracted dependency with the project and commit the consumer lockfile.
For a source dependency instead, use
`dax-core = { git = "https://github.com/savoy9/DaxParse-RS.git", tag = "v0.5.0" }`
with the selected tag. CI tests the extracted archive path, not a future remote tag.

**npm** installs the actual tarball without a Rust compiler or build scripts.
From an adjacent JS project:

```sh
npm install --ignore-scripts "../downloads/daxparse-wasm-$v.tgz"
node --input-type=module -e "import { init, validate } from '@daxparse/wasm'; await init(); console.log(validate('[x]'))"
```

For a browser build, import `@daxparse/wasm/wasm` as binary bytes and pass
them to `await init(bytes)`. The [production smoke test](../packages/dax-wasm/test/bundle.mjs)
uses esbuild's binary loader and runs the minified ESM in Chrome.

**uv** installs one matching wheel without Rust. In `downloads`, choose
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

Use an empty output directory. Older tags such as v0.1.1 use a parent-relative
license path rejected by recent maturin; use the matching prebuilt wheel or
the project-local license metadata from this revision. Source builds on other
platforms are best effort, not a workaround for unsupported Python ABIs.

## Maintainer procedure

1. Start a dedicated release branch at the reviewed `main` commit. Compare
   the previous release tag against its merge base with `main`; preserve
   release-only fixes and migration guidance without reverting newer work.
   Update every workspace package (including `daxparse`, `dax-arrow`, `dax-format` and the internal `dax-diagnostics`
   used by both bindings), the standalone downstream WASM example and its
   exact core requirement, their Cargo lockfiles, and the WASM npm package and
   lockfile. The core archive remains dependency-free. Leave the separate
   [cookbook](../examples/cookbook/README.md) pinned to its published release
   until deliberately retargeting it.
   Python derives its version from `dax-py`. Keep both packaged `LICENSE`
   copies identical to the root MIT text. Keep the crate's four fixture TSVs
   and their license in sync with `fixtures/` so extracted crate tests work
   offline. Run `python3 tools/release/verify.py`
   with Python 3.11+ to check versions. Only `vMAJOR.MINOR.PATCH` is accepted.
   Refresh the README release notes and their summary and link in Distribution.
2. Run **Distribution** on a branch with `publish_tag` empty. On PRs,
   `assemble` checks Linux and Windows wheels and CLIs against the common Linux
   archives without waiting for advisory macOS. PRs produce no release bundle.
   Main pushes, `v*` tag pushes and empty dispatches are full dry runs. The
   workflow compares the public pinned .NET oracle with both Rust replay
   streams, runs locked native and downstream builds, packs all bindings and
   installs them in a temporary directory on each OS. It checks the
   [source-build signatures](source-signatures.md) against the new tarball and
   wheel; refresh with `python docs/generate_signatures.py --source assets`
   after building both in `assets`. No private corpus is
   needed. Linux supplies the common archives. The final artifact contains
   a crate, npm tarball, three wheels, three CLI archives and `SHA256SUMS`.
   Check the exact inventory, checksums and versions before proceeding.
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

For a local one-host check, put the crate, npm tarball, matching wheel and
CLI archive (see Distribution's `Package standalone CLI` step) in `assets` and run
`python tools/release/verify.py --platform windows assets` (or `linux`/`macos`)
then `bash tools/release/smoke.sh assets` after `npm ci` in `packages/dax-wasm`.
The smoke test needs Chrome, Node 22, Cargo, Python 3.13 and uv. For a complete
set run `python tools/release/verify.py assets` once to create `SHA256SUMS`.

**Registry publication is disabled.** Do not infer ownership from package names.
Before any separate proposal to enable it, verify `dax-core` on crates.io,
the `@daxparse` npm scope and `@daxparse/wasm`, and `dax-parse` on PyPI,
including normalized-name conflicts, organization permissions and trusted
publisher identities. No registry credentials or upload steps are needed here.
