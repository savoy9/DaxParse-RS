"""Check release inputs and the actual payloads before running consumers or signing off."""

import argparse
from email.parser import BytesParser
import hashlib
import json
from pathlib import Path
import re
import tarfile
import tomllib
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[2]
RUST_LIBRARIES = ("core", "analysis", "format", "editor")
PLATFORMS = {
    "linux": "manylinux_2_28_x86_64",
    "macos": "macosx_11_0_arm64",
    "windows": "win_amd64",
}
CLI_TARGETS = {
    "linux": "x86_64-unknown-linux-gnu",
    "macos": "aarch64-apple-darwin",
    "windows": "x86_64-pc-windows-msvc",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def version(tag):
    def manifest(path):
        return tomllib.loads((ROOT / path / "Cargo.toml").read_text(encoding="utf-8"))

    core = manifest("crates/dax-core")["package"]["version"]
    require(re.fullmatch(r"(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}", core, re.ASCII), f"Invalid version {core}")
    if tag:
        require(tag == f"v{core}", f"Expected v{core}, got {tag}")
    workspace = manifest(".")["workspace"]
    libraries = {f"crates/dax-{part}": f"daxparse-{part}" for part in RUST_LIBRARIES}
    for path in [*workspace["members"], "examples/downstream-wasm"]:
        member = manifest(path)
        package = member["package"]
        require(package["version"] == core, f"Version mismatch: {path}")
        if path not in libraries:
            require(package["publish"] is False, f"Unexpected publishable package: {path}")
            continue
        name = libraries[path]
        key = Path(path).name
        require(package["name"] == name and package["publish"] == ["crates-io"]
                and member["lib"]["name"] == key.replace("-", "_"), f"Wrong Rust identity: {path}")
        requirement = f"={core}" if key in ("dax-core", "dax-analysis") else core
        require(workspace["dependencies"][key] == {"package": name, "path": path, "version": requirement},
                f"Stale workspace dependency: {key}")
    require(libraries.keys() <= set(workspace["members"]), "Missing Rust library")
    example = manifest("examples/downstream-wasm")
    pin = example["dependencies"]["dax-core"]
    require(pin["package"] == "daxparse-core" and pin["version"] == f"={core}", "Stale downstream pin")
    js = ROOT / "packages/dax-wasm"
    package = json.loads((js / "package.json").read_bytes())
    lock = json.loads((js / "package-lock.json").read_bytes())
    for item in (package, lock, lock["packages"][""]):
        require(item["name"] == "@daxparse/wasm" and item["version"] == core, "Stale npm metadata")
    return core


def license_text(data):
    require(data.decode().splitlines() == (ROOT / "LICENSE").read_text().splitlines(), "MIT text mismatch")


def tar_files(path, prefix, executable=None):
    files = {}
    with tarfile.open(path, "r:gz") as archive:
        for entry in archive:
            name = entry.name.removeprefix(prefix + "/")
            require(entry.isfile() and name != entry.name and name not in files and entry.size > 0,
                    f"Unexpected or empty member: {entry.name}")
            if name == executable:
                require(entry.mode & 0o100, f"Not executable: {entry.name}")
            files[name] = archive.extractfile(entry).read()
    license_text(files["LICENSE"])
    return files


def check_cli(path, platform):
    name = "daxparse.exe" if platform == "windows" else "daxparse"
    files = tar_files(path, path.name.removesuffix(".tar.gz"), None if platform == "windows" else name)
    require(files.keys() == {name, "LICENSE"}, f"Unexpected CLI contents: {path}")
    binary = files[name]
    if platform == "windows":
        pe = int.from_bytes(binary[60:64], "little")
        matches = binary.startswith(b"MZ") and binary[pe:pe + 6] == b"PE\0\0\x64\x86"
        require(not re.search(rb"vcruntime\d+(_\d+)?\.dll\0", binary, re.I),
                f"CLI requires an external Visual C++ runtime: {path}")
    elif platform == "linux":
        matches = binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\0"
    else:
        matches = binary.startswith(b"\xcf\xfa\xed\xfe\x0c\0\0\x01")
    require(matches, f"Wrong CLI format or architecture: {path}")


def check_crate(path, release, part="core"):
    name = f"daxparse-{part}"
    files = tar_files(path, f"{name}-{release}")
    manifest = tomllib.loads(files["Cargo.toml"].decode())
    package = manifest["package"]
    require(package["name"] == name and package["version"] == release
            and package["license"] == "MIT" and package["publish"] == ["crates-io"]
            and manifest["lib"]["name"] == f"dax_{part}", f"Invalid crate metadata: {name}")
    if part != "core":
        for key in (["dax-core", "dax-analysis"] if part == "editor" else ["dax-core"]):
            dep = manifest["dependencies"][key]
            require(dep["package"] == key.replace("dax-", "daxparse-") and dep["version"] == f"={release}"
                    and not dep.keys() & {"path", "git", "registry", "registry-index"},
                    f"Invalid dependency: {name} -> {key}")
        if part == "editor":
            for fixture in ("fixtures/editor-structure.tsv", "fixtures/LICENSE"):
                require(files[fixture] == (ROOT / fixture).read_bytes(), f"Stale editor fixture: {fixture}")
        return
    require(not any(key.endswith("dependencies") for table in [manifest, *manifest.get("target", {}).values()]
                    for key in table), "Core must be dependency-free")
    base = ROOT / "crates/dax-core"
    sources = {file.relative_to(base).as_posix() for folder in ("src", "tests")
               for file in (base / folder).rglob("*.rs")}
    fixtures = {"fixtures/messages.tsv", "fixtures/diagnostics.tsv", "fixtures/documents.tsv",
                "fixtures/splices.tsv", "fixtures/LICENSE"}
    require(files.keys() == sources | fixtures | {"Cargo.toml", "Cargo.toml.orig", "Cargo.lock", "README.md",
                                                  "LICENSE", ".cargo_vcs_info.json"}, "Unexpected crate contents")
    for name in fixtures:
        require(files[name] == (ROOT / name).read_bytes(), f"Stale crate fixture: {name}")
    for name in sources:
        require(files[name] == (base / name).read_bytes(), f"Stale crate source: {name}")


def check_js(path, release):
    files = tar_files(path, "package")
    require(files.keys() == {"LICENSE", "README.md", "package.json", "node.js", "dist/index.js",
                             "dist/index.d.ts", "pkg/dax_wasm.js", "pkg/dax_wasm_bg.wasm"},
            "Unexpected npm contents")
    package = json.loads(files["package.json"])
    require(package["name"] == "@daxparse/wasm" and package["version"] == release
            and package["license"] == "MIT" and package["private"] is True, "Invalid npm metadata")
    require(files["pkg/dax_wasm_bg.wasm"].startswith(b"\0asm"), "Missing WASM header")
    require(b"function init(" in files["dist/index.d.ts"], "Missing type declarations")


def check_metadata(data, release):
    base = ROOT / "crates/dax-py"
    project = tomllib.loads((base / "pyproject.toml").read_text(encoding="utf-8"))["project"]
    metadata = BytesParser().parsebytes(data)
    for field, value in {
        "Name": "dax-parse", "Version": release, "Requires-Python": ">=3.9",
        "License-Expression": "MIT", "License-File": "LICENSE", "Summary": project["description"],
    }.items():
        require(metadata.get_all(field) == [value], f"Invalid wheel {field}")
    require(sorted(metadata.get_all("Provides-Extra", [])) == ["arrow", "test"]
            and sorted(metadata.get_all("Requires-Dist", [])) == [
                "pyarrow>=16 ; extra == 'arrow'", "pyarrow>=16 ; extra == 'test'", "pytest>=8 ; extra == 'test'",
            ], "Unexpected wheel dependencies")
    urls = [f"{label}, {url}" for label, url in project["urls"].items()]
    require(sorted(metadata.get_all("Project-URL", [])) == sorted(urls), "Stale wheel URLs")
    readme = (base / "README.md").read_text(encoding="utf-8")
    content_type, = metadata.get_all("Description-Content-Type", [])
    require(content_type.split(";")[0] == "text/markdown"
            and metadata.get_payload(decode=True).decode().rstrip("\r\n").splitlines()
            == readme.rstrip("\n").splitlines(),
            "Missing or stale wheel README")


def check_wheel(path, release, platform):
    info = f"dax_parse-{release}.dist-info/"
    native = "dax_parse/_native" + (".pyd" if platform == "windows" else ".abi3.so")
    sources = {"dax_parse/__init__.py", "dax_parse/__init__.pyi", "dax_parse/py.typed",
               "dax_parse/document.py", "dax_parse/editor.py", "dax_parse/syntax.py", "dax_parse/text.py"}
    expected = sources | {native}
    expected.update(info + name for name in ("METADATA", "WHEEL", "RECORD", "licenses/LICENSE",
                                             "sboms/dax-py.cyclonedx.json"))
    with ZipFile(path) as wheel:
        require(sorted(wheel.namelist()) == sorted(expected), f"Unexpected wheel contents: {path}")
        require(wheel.testzip() is None and all(wheel.getinfo(name).file_size for name in expected
                if name != "dax_parse/py.typed"), f"Corrupt or empty wheel member: {path}")
        license_text(wheel.read(info + "licenses/LICENSE"))
        for name in sources:
            source = ROOT / "crates/dax-py/python" / name
            require(wheel.read(name).splitlines() == source.read_bytes().splitlines(), f"Stale wheel file: {name}")
        header = {"linux": b"\x7fELF", "macos": b"\xcf\xfa\xed\xfe", "windows": b"MZ"}[platform]
        with wheel.open(native) as extension:
            require(extension.read(len(header)) == header, f"Wrong native binary format: {path}")
        check_metadata(wheel.read(info + "METADATA"), release)
        wheel_info = BytesParser().parsebytes(wheel.read(info + "WHEEL"))
        require(wheel_info.get_all("Tag") == [f"cp39-abi3-{PLATFORMS[platform]}"], f"Wrong ABI: {path}")


def packages(directory, release, platform=None):
    crate = directory / f"dax-core-{release}.crate"
    js = directory / f"daxparse-wasm-{release}.tgz"
    wheels = {key: directory / f"dax_parse-{release}-cp39-abi3-{value}.whl"
              for key, value in PLATFORMS.items() if not platform or platform == key}
    clis = {key: directory / f"daxparse-{release}-{CLI_TARGETS[key]}.tar.gz" for key in wheels}
    return crate, js, wheels, clis


def verify(directory, release, platform):
    crate, js, wheels, clis = packages(directory, release, platform)
    expected = {crate, js, *wheels.values(), *clis.values()}
    require(set(directory.iterdir()) == expected, f"Expected exactly: {sorted(p.name for p in expected)}")
    check_crate(crate, release)
    check_js(js, release)
    for key, path in wheels.items():
        check_wheel(path, release, key)
        check_cli(clis[key], key)
    if not platform:
        with (directory / "SHA256SUMS").open("x", encoding="ascii", newline="\n") as sums:
            for path in sorted(expected):
                sums.write(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag")
    parser.add_argument("--platform", choices=PLATFORMS, help="Check one host instead of assembling a release")
    parser.add_argument("directory", type=Path, nargs="?")
    args = parser.parse_args()
    release = version(args.tag)
    if args.directory:
        verify(args.directory, release, args.platform)
    print(release)
