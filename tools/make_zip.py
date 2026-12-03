"""リリースに付ける zip(dist\\slice-sight-v<版>-win-x64.zip)を作る。中身は exe・README・LICENSE・部品のライセンス。

先に `cargo build --release -p slicesight-app` を済ませておく。zip の中の区切りは「/」(Python の zipfile)。

    python tools/make_zip.py
"""

import re
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]


def main() -> None:
    version = re.search(r'^version = "([^"]+)"', (REPO / "Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)
    exe = REPO / "target" / "release" / "slice-sight.exe"
    if not exe.exists():
        raise SystemExit("target\\release\\slice-sight.exe がありません。先に cargo build --release -p slicesight-app")
    dist = REPO / "dist"
    dist.mkdir(exist_ok=True)
    out = dist / f"slice-sight-v{version}-win-x64.zip"
    folder = f"slice-sight-v{version}"
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(exe, f"{folder}/slice-sight.exe")
        for name in ["README.md", "LICENSE", "THIRD-PARTY-NOTICES.md", "CHANGELOG.md"]:
            z.write(REPO / name, f"{folder}/{name}")
    print(out, out.stat().st_size)


if __name__ == "__main__":
    main()
