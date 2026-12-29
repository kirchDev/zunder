"""Offline Linux integration test. Run only inside the disposable sandbox in the guide."""

import functools
import hashlib
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading

PINS = {
    "gitignore-sync": ("0.13.0", "6afc0e0fe86c10d9cdb5260bef4f1feac65aa0a3c22a25262214756b925705ed"),
    "forgemap": ("0.27.0", "8a2ae3ad30fe82cadbb13f35974f1d92badcc9be74f2fd5c2686f153a96de0b7"),
}
TARGET = "x86_64-unknown-linux-musl"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build(src, tool, version, public, output):
    # Only the fixture payloads and the genuine-sample probe need a different version.
    for name in ("Cargo.toml", "Cargo.lock"):
        path = src / name
        text = path.read_text()
        start = text.index('version = "', text.index(f'name = "{tool}"')) + len('version = "')
        path.write_text(text[:start] + version + text[text.index('"', start):])
    shutil.copyfile(public, src / "minisign.pub")
    subprocess.run(["cargo", "build", "--frozen", "--quiet"], cwd=src, check=True)
    shutil.copy(src / "target/debug" / tool, output)
    return output


def publish(root, tool, version, binary, signer):
    tag = "v" + version
    release = root / tag
    release.mkdir(parents=True)
    archive = release / f"{tool}-{TARGET}.tar.gz"
    with tarfile.open(archive, "w:gz", compresslevel=1) as tar:
        tar.add(binary, arcname=tool)
    sums = release / "SHA256SUMS"
    sums.write_text(f"{digest(archive)}  {archive.name}\n")
    for path in (archive, sums):
        comment = f"{tool} tag={tag} file={path.name} sha256={digest(path)}"
        subprocess.run(["minisign", "-Sm", path, "-s", signer, "-x", str(path) + ".sig",
                        "-t", comment], check=True)


class Mirror(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.requests.append(self.path)
        self.path = self.path.removeprefix("/releases/download")
        super().do_GET()


def state(binary):
    receipt = binary.with_name(".forgemap-standalone")
    if binary.name == "forgemap" and os.path.lexists(receipt):
        assert binary.samefile(receipt)
        return digest(binary), digest(receipt)
    return digest(binary), "-"


def step(tool, home, root, case, version, signer, expected, *, installer=None):
    """Offer one tag through the real selector or the pinned installer."""

    binary = home / ".local/bin" / tool
    before = state(binary)
    tag = "v" + version
    (root / "releases").mkdir(exist_ok=True)
    (root / "releases/latest").write_text(json.dumps({"tag_name": tag}))
    handler = functools.partial(Mirror, directory=root)
    with http.server.HTTPServer(("127.0.0.1", 0), handler) as server:
        server.requests = []
        url = f"http://127.0.0.1:{server.server_port}"
        prefix = tool.upper().replace("-", "_")
        env = {"HOME": str(home), "PATH": f"{binary.parent}:{os.environ['PATH']}",
               "XDG_CACHE_HOME": str(home / ".cache"), "NO_COLOR": "1",
               f"{prefix}_API_URL": url, f"{prefix}_DOWNLOAD_URL": url + "/releases/download"}
        command = [binary, "self-update", "--yes"]
        if installer:
            # The pinned shell installers take an explicit version. Only their
            # transport points to HTTP in this network-isolated test.
            script = home / "install.sh"
            script.write_text(installer.replace("https://github.com/kirchDev/forgemap", url)
                              .replace("'=https'", "'=http'"))
            env["GITIGNORE_SYNC_RELEASE_URL"] = url + "/releases/download"
            command = ["sh", script, "--version", version]
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            result = subprocess.run(command, env=env, cwd=home,
                                    capture_output=True, text=True, timeout=90)
        finally:
            server.shutdown()
            worker.join()
    after = state(binary)
    reported = subprocess.check_output([binary, "--version"], env=env, cwd=home, text=True).strip()
    status = 0 if expected else 1
    diagnostic = "installed" if expected else ("key-id-mismatch" if installer else "wrong-signer")
    evidence = (result.stdout, result.stderr, server.requests)
    assert result.returncode == status, evidence
    if not installer:
        assert "/releases/latest" in server.requests, evidence
    base = "/releases/download/" + tag
    required = ["SHA256SUMS", f"{tool}-{TARGET}.tar.gz", f"{tool}-{TARGET}.tar.gz.sig"]
    if tool == "forgemap":
        required.append("SHA256SUMS.sig")
        if installer and not expected:
            required = ["SHA256SUMS", "SHA256SUMS.sig"]
    assert all(f"{base}/{name}" in server.requests for name in required), evidence
    if expected:
        assert reported.split()[-1] == version and after[0] == digest(expected), evidence
    else:
        reason = "Signature key id" if installer else f"not signed by the {tool} release key"
        assert reason in result.stderr + result.stdout, evidence
        assert after == before and reported.split()[-1] == PINS[tool][0], evidence
    assert (before[1] != "-") == (tool == "forgemap" and case != "absent")
    assert (before[1] == "-") == (after[1] == "-")
    print(tool, case, tag, signer, f"exit={result.returncode}", reported.split()[-1],
          diagnostic, *before, "->", *after, flush=True)


def fresh(work, case, tool, initial):
    home = work / case
    binary = home / ".local/bin" / tool
    binary.parent.mkdir(parents=True)
    shutil.copy(initial, binary)
    if tool == "forgemap":
        os.link(binary, binary.with_name(".forgemap-standalone"))
    return home


def check(work, tool, samples, keys):
    version, pin = PINS[tool]
    archive = samples / f"{tool}.tgz"
    assert digest(archive) == pin
    with tarfile.open(archive) as tar:
        tar.extractall(work, filter="data")
    src, = work.glob("kirchDev-*")
    public = work / "original.pub"
    shutil.copy(src / "minisign.pub", public)
    name = f"{tool}-{TARGET}.tar.gz"
    original = work / "genuine" / ("v" + version)
    original.mkdir(parents=True)
    cached = Path(os.environ["ZUNDER_FIXTURE_CACHE"]) / name
    pins = json.loads(Path("fixtures/releases.json").read_text())
    assert digest(cached) == pins[name]["sha256"]
    shutil.copy(cached, original / name)
    for file in ("SHA256SUMS", "SHA256SUMS.sig", name + ".sig"):
        shutil.copy(samples / f"{tool}.{file}", original / file)
    for file in ("SHA256SUMS", name):
        path = original / file
        subprocess.run(["minisign", "-Vqm", path, "-p", public, "-x", str(path) + ".sig"], check=True)
        comment = Path(str(path) + ".sig").read_text().splitlines()[2]
        assert comment == f"trusted comment: {tool} tag=v{version} file={file} sha256={digest(path)}"
    with tarfile.open(cached) as tar:
        tar.extractall(original, filter="data")
    probe = build(src, tool, "0.0.0", public, work / "probe")
    home = fresh(work, "parity", tool, probe)
    step(tool, home, original.parent, "sample", version, "published", original / tool)

    a = keys / "A.pub"
    start = build(src, tool, version, a, work / "start")
    series = version.rsplit(".", 1)[0]
    next_version = f"{series}.1"
    control = build(src, tool, next_version, a, work / "control")
    publish(work / "ordinary", tool, next_version, control, keys / "A")
    home = fresh(work, "ordinary-home", tool, start)
    step(tool, home, work / "ordinary", "control", next_version, "A", control)

    b = keys / "B.pub"
    bridge = build(src, tool, next_version, b, work / "bridge")
    second = f"{series}.2"
    latest = build(src, tool, second, b, work / "latest")
    third = f"{series}.3"
    successor = build(src, tool, third, b, work / "successor")
    releases = work / "offers"
    publish(releases, tool, second, latest, keys / "B")
    home = fresh(work, "direct-home", tool, start)
    step(tool, home, releases, "direct", second, "B", None)
    if tool == "forgemap":
        home = fresh(work, "receiptless-home", tool, start)
        (home / ".local/bin/.forgemap-standalone").unlink()
        step(tool, home, releases, "absent", second, "B", None)

    publish(releases, tool, next_version, bridge, keys / "A")
    home = fresh(work, "bridge-home", tool, start)
    step(tool, home, releases, "bridge", next_version, "A", bridge)
    step(tool, home, releases, "follow", second, "B", latest)
    home = fresh(work, "missed-home", tool, start)
    step(tool, home, releases, "missed", second, "B", None)

    # Trust B from the local key generator, independently of the mirror.
    installer = (src / "install.sh").read_text()
    old = public.read_text().splitlines()[1]
    assert installer.count(old) == 1
    installer = installer.replace(old, b.read_text().splitlines()[1])
    wrong = work / "wrong"
    publish(wrong, tool, second, latest, keys / "A")
    home = fresh(work, "wrong-home", tool, start)
    step(tool, home, wrong, "mismatch", second, "A", None, installer=installer)
    home = fresh(work, "reinstall-home", tool, start)
    step(tool, home, releases, "reinstall", second, "B", latest, installer=installer)
    publish(releases, tool, third, successor, keys / "B")
    step(tool, home, releases, "subsequent", third, "B", successor)


def main(samples):
    if not __debug__ or os.uname().machine != "x86_64" or sys.platform != "linux":
        raise RuntimeError("Require x86_64 Linux with assertions enabled")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir="/tmp") as temp:
        keys = Path(temp)
        for key in ("A", "B"):
            subprocess.run(["minisign", "-G", "-W", "-p", keys / (key + ".pub"),
                            "-s", keys / key], check=True, stdout=subprocess.DEVNULL)
        for tool in PINS:
            check(keys / tool, tool, samples, keys)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
