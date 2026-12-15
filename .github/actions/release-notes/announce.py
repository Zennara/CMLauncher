"""Check player notes locally or announce a newly published GitHub release."""
import argparse
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import urlencode


PRODUCTS = {
    "Zennara/CMLauncher": ("CMLauncher", "cmlauncher.png"),
    "Zennara/CMZ-Redux-Releases": ("CMZ Redux", "cmz-redux.png"),
}
ART = "https://raw.githubusercontent.com/Zennara/CMLauncher/e88c1e556f35e0fdb66899a5bb5fbbe3ef40812e/native/crates/launcher-app/assets/"
COLORS = {"alpha": 0xFFFF00, "beta": 0xFFA500, "rc": 0xFF0000, None: 0x649EC6}
VERSION = re.compile(r"v\d+\.\d+\.\d+(?:\.\d+)?(?:-(alpha|beta|rc)(?:\.?\d+)?)?", re.ASCII)


def validate(body):
    """Preserve the original Markdown. Normalize line endings only for checks."""
    if not isinstance(body, str) or not body or len(body.encode("utf-16-le")) // 2 > 4096:
        raise ValueError("Expected a nonempty Discord description of at most 4096 characters")
    lines = body.splitlines()
    if any(marker in body.lower() for marker in ("[confirm]", "/api/webhooks/")):
        raise ValueError("Remove unresolved markers or webhook URLs")
    if not lines or lines[0].startswith(("#", "-", ">")) or any(line != line.strip() for line in lines):
        raise ValueError("Start with a short introduction and trim trailing spaces")
    gap = 2 if len(lines) > 1 and lines[1].startswith("> ") and lines[1][2:].strip() else 1
    if lines[gap:gap + 2] != ["", "## Full Changelog"] or lines.count("") != 1:
        raise ValueError("Use one intro line, an optional warning, then one blank line before ## Full Changelog")
    section = None
    bullets = 0
    for line in lines[gap + 2:]:
        if line.startswith("### ") and line[4:].strip():
            if section and (not bullets or section.casefold() == "bug fixes"):
                raise ValueError("Fill each section and put Bug Fixes last")
            section, bullets = line[4:], 0
        elif section and line.startswith("- ") and line[2:].strip():
            bullets += 1
        else:
            raise ValueError("Use ### headings followed by single-line bullets")
    if not bullets:
        raise ValueError("Include at least one section with a bullet")


def payload(repo, tag, body):
    validate(body)
    version = VERSION.fullmatch(tag)
    if repo not in PRODUCTS or not version or len(tag) > 60:
        raise ValueError("Unsupported release repository or version")
    name, icon = PRODUCTS[repo]
    return {
        "username": f"{name} {tag}",
        "avatar_url": ART + icon,
        "allowed_mentions": {"parse": []},
        "embeds": [{"description": body, "color": COLORS[version[1]]}],
    }



def github(repo, endpoint, data=None):
    cmd = ["gh", "api", f"repos/{repo}/{endpoint}"]
    if data is None:
        cmd.extend(["--paginate", "--slurp"])
    else:
        cmd.extend(["--method", "POST", "--input", "-"])
    env = os.environ.copy()
    env.pop("DISCORD_RELEASE_WEBHOOK", None)
    return json.loads(subprocess.check_output(
        cmd, input=None if data is None else json.dumps(data).encode(), env=env
    ))


def destination(url):
    match = re.fullmatch(r"https://discord\.com(/api/webhooks/[0-9]+/[A-Za-z0-9_-]+)\?thread_id=([0-9]+)", url)
    if not match:
        raise ValueError("Missing or invalid release webhook or thread")
    return match.groups()


def deliver(target, message):
    path, thread = target
    query = urlencode({"thread_id": thread, "wait": "true"})
    connection = http.client.HTTPSConnection("discord.com", timeout=20)
    try:
        connection.request("POST", path + "?" + query, json.dumps(message).encode(),
                           {"Content-Type": "application/json", "User-Agent": "CMReleaseNotes/1.0"})
        response = connection.getresponse()
        if response.status != 200:
            raise RuntimeError(f"Discord returned HTTP {response.status}")
        result = json.loads(response.read())
        if not result.get("id") or result.get("channel_id") != thread:
            raise RuntimeError("Discord did not confirm delivery to the requested thread")
    finally:
        connection.close()


def process(repo, event_name, event, sha):
    preview = event_name == "workflow_dispatch"
    if preview:
        tag = event["inputs"]["tag"]
    elif event_name == "release" and event["action"] == "published" and not event["release"]["draft"]:
        tag = event["release"]["tag_name"]
    else:
        return
    if repo not in PRODUCTS or not VERSION.fullmatch(tag):
        raise ValueError("Unsupported repository or version")
    release, = github(repo, f"releases/tags/{tag}")
    if release["draft"] or release["tag_name"] != tag:
        raise ValueError("Expected a published release")
    message = payload(repo, tag, release["body"])
    if preview:
        print("Preview validated for", message["username"])
        return
    if any(release[k] != event["release"][k] for k in ("id", "body")):
        raise ValueError("Release changed since publication. Review before announcing.")
    if not re.fullmatch("[0-9a-f]{40}", sha):
        raise ValueError("Invalid release commit")
    context = "discord/release/" + tag
    pages = github(repo, f"commits/{sha}/statuses?per_page=100")
    # Status pages are newest first. A maintainer can resolve an interrupted attempt.
    latest = next((s["state"] for page in pages for s in page if s["context"] == context), None)
    if latest == "success":
        print("Already announced", tag)
        return
    if latest == "pending":
        raise RuntimeError("Check Discord before retrying an unconfirmed delivery")
    target = destination(os.environ.get("DISCORD_RELEASE_WEBHOOK", ""))

    def mark(state, description):
        github(repo, f"statuses/{sha}", dict(context=context, state=state, description=description))

    # Record the attempt first. A timeout after Discord accepts a post must not duplicate it.
    mark("pending", "Check Discord before retrying if delivery is interrupted")
    deliver(target, message)
    mark("success", "Release announcement delivered")
    print("Delivered", message["username"])


def main():
    args = argparse.ArgumentParser()
    mode = args.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", type=Path, metavar="NOTES.md")
    mode.add_argument("--event", action="store_true")
    options = args.parse_args()
    if options.check:
        body = options.check.read_text(encoding="utf-8-sig")
        validate(body)
        print(body)
    else:
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        process(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_EVENT_NAME"], event,
                os.environ["GITHUB_SHA"])


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError) as exc:
        sys.exit(str(exc))
    except Exception:
        sys.exit("Release check or delivery failed. Check GitHub and Discord before retrying.")
