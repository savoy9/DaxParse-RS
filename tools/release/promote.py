"""Stage only approved GitHub Release wheels, without importing their contents."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from verify import check_wheel, packages, require, version


def check_release(record, release, approved):
    require(record["tag_name"] == f"v{release}" and record["draft"] is False
            and record["prerelease"] is False and record["published_at"], "Not the published stable release")
    crate, js, wheels, clis = packages(Path("dist"), release)
    expected = {crate, js, *wheels.values(), *clis.values()}
    assets = {item["name"]: item for item in record["assets"]}
    require(len(assets) == len(record["assets"])
            and assets.keys() == {path.name for path in expected} | {"SHA256SUMS"},
            "Unexpected release inventory")
    for asset in assets.values():
        require(asset["state"] == "uploaded" and isinstance(asset["id"], int)
                and re.fullmatch(r"sha256:[0-9a-f]{64}", asset["digest"]), "Invalid asset identity")
    # Reproduce Distribution's canonical manifest from GitHub's asset digests.
    manifest = "".join(f"{assets[name]['digest'][7:]}  {name}\n"
                       for name in sorted(path.name for path in expected)).encode()
    require(hashlib.sha256(manifest).hexdigest() == approved
            and assets["SHA256SUMS"]["digest"] == f"sha256:{approved}", "Unapproved release checksums")
    return assets, wheels


def stage(record, release, approved):
    assets, wheels = check_release(record, release, approved)

    def download(name):
        asset = assets[name]
        data = subprocess.check_output([
            "gh", "api", "-H", "Accept: application/octet-stream",
            f"repos/{os.environ['GITHUB_REPOSITORY']}/releases/assets/{asset['id']}",
        ])
        require(f"sha256:{hashlib.sha256(data).hexdigest()}" == asset["digest"], f"Corrupt download: {name}")
        return data

    download("SHA256SUMS")
    Path("dist").mkdir()
    for key, path in wheels.items():
        path.write_bytes(download(path.name))
        check_wheel(path, release, key)


if __name__ == "__main__":
    stage(json.loads(Path(sys.argv[1]).read_bytes()), version(os.environ["GITHUB_REF_NAME"]),
          os.environ["MANIFEST_SHA256"])
