"""Rehearse a standalone daxparse-cli install from a local GitHub release."""

import argparse
import base64
import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import sysconfig
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "release"))
from verify import CLI_TARGETS, check_cli, require, tar_files


def host():
    if sys.platform == "win32" and sysconfig.get_platform() == "win-amd64":
        return "windows", "win_amd64", "daxparse.exe"
    if (sys.platform == "darwin" and platform.machine() == "arm64"
            and int(platform.mac_ver()[0].split(".")[0]) >= 15):
        return "macos", "macosx_15_0_arm64", "daxparse"
    raise ValueError("Rehearsal requires Windows x64 or Apple silicon macOS 15+; "
                     "the Ubuntu CLI has no verified manylinux tag")


def payload(downloads, version, system, work):
    require(re.fullmatch(r"(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}", version, re.ASCII),
            "Expected MAJOR.MINOR.PATCH")
    folder = f"daxparse-{version}-{CLI_TARGETS[system]}"
    archive = work / f"{folder}.tar.gz"
    data = (downloads / archive.name).read_bytes()
    sums = (downloads / "SHA256SUMS").read_text(encoding="ascii").splitlines()
    matches = [line for line in sums if line.endswith(archive.name)]
    require(matches == [f"{hashlib.sha256(data).hexdigest()}  {archive.name}"],
            f"Missing, duplicate or incorrect SHA256SUMS entry for {archive.name}")
    archive.write_bytes(data)
    check_cli(archive, system)
    return tar_files(archive, folder)


def build_wheel(directory, version, target, executable, files):
    stem = f"daxparse_cli-{version}"
    info = f"{stem}.dist-info"
    tag = f"py3-none-{target}"
    members = {
        f"{stem}.data/scripts/{executable}": files[executable],
        f"{info}/licenses/LICENSE": files["LICENSE"],
        f"{info}/METADATA": (
            f"Metadata-Version: 2.4\nName: daxparse-cli\nVersion: {version}\n"
            "Summary: Standalone DaxParse CLI\nLicense-Expression: MIT\nLicense-File: LICENSE\n"
        ).encode(),
        f"{info}/WHEEL": (
            f"Wheel-Version: 1.0\nGenerator: daxparse-cli-smoke\nRoot-Is-Purelib: false\nTag: {tag}\n"
        ).encode(),
    }
    records = []
    with ZipFile(directory / f"{stem}-{tag}.whl", "x") as wheel:
        for name, data in members.items():
            entry = ZipInfo(name)
            entry.create_system = 3
            entry.external_attr = (0o100755 if name.endswith(f"/{executable}") else 0o100644) << 16
            wheel.writestr(entry, data, compress_type=ZIP_DEFLATED)
            digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
            records.append(f"{name},sha256={digest.decode()},{len(data)}\n")
        wheel.writestr(f"{info}/RECORD", "".join(records) + f"{info}/RECORD,,\n")


def smoke(directory, version):
    uvx = shutil.which("uvx")
    require(uvx, "Install uv first; uvx not found on PATH")
    command = [uvx, "--offline", "--no-index", "--find-links", str(directory),
               "--isolated", "--no-cache", "--no-config", "--no-python-downloads",
               "--python", sys.executable, "--from", "daxparse-cli", "daxparse"]
    cwd = directory / "empty"
    cwd.mkdir()
    env = {key: value for key, value in os.environ.items()
           if not key.startswith(("UV_", "PYTHON", "VIRTUAL_ENV", "CONDA_"))}
    env["PATH"] = str(cwd)
    for expected, args, marker in [
        (0, ["--help"], f"daxparse {version}\nUsage: daxparse"),
        (0, ["check", "-e", "SUM(Sales[Amount])"], "<inline:1>: valid"),
        (1, ["check", "-e", "SUM("], "Error DAXP"),
        (2, ["--unknown-option"], "invalid option '--unknown-option'"),
        (3, ["check", "missing.dax"], "daxparse: missing.dax:"),
        (4, ["fix", "--diagnostic", "0", "-e", "F(-1"], "refused: AmbiguousPlacement"),
    ]:
        result = subprocess.run(command + args, cwd=cwd, env=env, capture_output=True,
                                stdin=subprocess.DEVNULL, encoding="utf-8")
        output = result.stderr if expected else result.stdout
        require(result.returncode == expected and marker in output,
                f"{args}: expected exit {expected} and {marker!r}, got exit {result.returncode}: "
                f"{result.stdout}{result.stderr}")
        print(f"daxparse {' '.join(args)} -> {expected}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("downloads", type=Path)
    parser.add_argument("version", help="GitHub release version without v")
    args = parser.parse_args()
    system, target, executable = host()
    with TemporaryDirectory() as tmp:
        work = Path(tmp)
        files = payload(args.downloads, args.version, system, work)
        wheelhouse = work / "wheels"
        wheelhouse.mkdir()
        build_wheel(wheelhouse, args.version, target, executable, files)
        smoke(wheelhouse, args.version)
