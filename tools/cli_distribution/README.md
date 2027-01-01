# Rehearse a standalone CLI install

This is a local experiment for **after v0.6.1**, not a release channel.
The proposed `uvx --from daxparse-cli daxparse` installs a native command,
not the `dax-parse` Python library. Neither package needs to depend on the
other. Nothing here publishes or retains a wheel.

Start with [verified GitHub release downloads](../../docs/releases.md)
from a trusted tag. Use an installed Python 3.11+ and `uv` with `uvx` on
`PATH`. From the checkout root, for example, with the v0.6.0 downloads:

```sh
python -IB tools/cli_distribution/smoke.py downloads 0.6.0
```

The script uses only `SHA256SUMS` and the matching `daxparse-VERSION-TARGET.tar.gz`.
It checks the archive digest, layout, license and binary format with the
existing release checks before packaging the original executable in the
wheel's `.data/scripts` directory. No Rust rebuild, Python launcher or
runtime download is involved. Checksums alone do not establish provenance:
this runs the downloaded executable.

Each invocation uses `uvx --offline --no-index --find-links <temporary-directory>
--isolated --no-cache --no-config --no-python-downloads --python <current-python>
--from daxparse-cli daxparse` from an empty directory with no system commands on
`PATH`. Expect versioned help and valid DAX (0), invalid DAX (1), bad option
(2), missing file (3) and refused fix (4), with matching CLI output.

| Native archive target | Rehearsal policy |
|---|---|
| `x86_64-pc-windows-msvc` | Windows x64 Python; `py3-none-win_amd64`, static MSVC runtime. |
| `aarch64-apple-darwin` | Native Apple silicon Python on macOS 15+; conservative `py3-none-macosx_15_0_arm64` based on the release runner. Run on that host before considering distribution. |
| `x86_64-unknown-linux-gnu` | No wheel. The CLI is built on Ubuntu 24.04, not in the library's manylinux 2.28 environment. Establish and audit a baseline and test on the oldest supported host first. |

The tags describe the local experiment, not a support guarantee. `py3-none`
means the executable does not link to Python. Other architectures are out
of scope. Use the [standalone archives](../../docs/releases.md#standalone-cli)
for current installs.

## Owner steps for later distribution

- **uvx:** No account for this rehearsal. For public PyPI, use a verified
  PyPI account with 2FA. Check the separate `daxparse-cli` name and, once a
  workflow and protected environment are agreed, configure a
  [pending Trusted Publisher](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/)
  for `savoy9/DaxParse-RS`, that workflow filename and environment. This
  neither reserves the name nor reuses a publisher for `dax-parse`.
- **WinGet:** The [installer schema](https://github.com/microsoft/winget-cli/blob/master/schemas/JSON/manifests/v1.28.0/manifest.installer.1.28.0.json)
  supports ZIP, not the existing `.tar.gz`. Reuse the verified Windows x64
  executable and `LICENSE` in a new versioned ZIP with its own SHA-256.
  Use a nested portable installer with a `daxparse` alias. Validate and
  test it on Windows before a [community manifest PR](https://learn.microsoft.com/en-us/windows/package-manager/package/repository)
  using GitHub; follow the Microsoft CLA bot if prompted. This is not a
  Microsoft Store registration.
- **Homebrew:** A [third-party tap](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)
  can use the Apple silicon `.tar.gz` directly with its versioned release
  URL and SHA-256. Use GitHub to host a public `homebrew-<tap>` repository;
  no separate Homebrew account is needed. Restrict to macOS ARM64, install
  `daxparse` and its license, and test on a clean Mac, including Gatekeeper
  behavior. Do not assume Intel or Linux support or acceptance in
  [Homebrew core](https://docs.brew.sh/Acceptable-Formulae).
