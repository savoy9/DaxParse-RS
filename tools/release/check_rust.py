"""Run a standalone consumer against Cargo's four new archives before publication."""

from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

from verify import RUST_LIBRARIES, check_crate, require, version


def check(directory, release, work):
    dependencies = []
    patches = []
    for part in RUST_LIBRARIES:
        name = f"daxparse-{part}"
        folder = f"{name}-{release}"
        archive = directory / f"{folder}.crate"
        check_crate(archive, release, part)
        with tarfile.open(archive) as crate:
            crate.extractall(work, filter="data")
        features = ', features = ["_bindings"]' if part == "analysis" else ""
        dependencies.append(f'{name} = {{ version = "={release}"{features} }}')
        patches.append(f'{name} = {{ path = "{folder}" }}')

    (work / "src").mkdir()
    shutil.copyfile(Path(__file__).with_name("consumer.rs"), work / "src/main.rs")
    (work / "Cargo.toml").write_text("\n".join([
        "[workspace]", "[package]", 'name = "consumer"', 'version = "0.0.0"', 'edition = "2024"',
        "[dependencies]", *dependencies, "[patch.crates-io]", *patches, "",
    ]), encoding="utf-8")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=work, check=True)
    locked = tomllib.loads((work / "Cargo.lock").read_text(encoding="utf-8"))
    actual = [(p["name"], p["version"], p.get("source")) for p in locked["package"]
              if p["name"].startswith(("daxparse-", "dax-"))]
    expected = {(f"daxparse-{part}", release, None) for part in RUST_LIBRARIES}
    require(len(actual) == len(expected) and set(actual) == expected,
            f"Mixed or missing DaxParse dependencies: {actual}")
    subprocess.run(["cargo", "run", "--frozen"], cwd=work, check=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(sys.argv[1]), version(""), Path(tmp))
