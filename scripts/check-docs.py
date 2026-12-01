#!/usr/bin/env python3
"""Check repository Markdown and the handwritten CLI reference against Clap."""

import argparse
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
REFERENCE = ROOT / "docs/reference/cli.md"
LEARN = ROOT / "docs/learn.md"
MANIFEST = ROOT / "docs/urls.txt"

HEADING = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.+?)\s*#*\s*$")
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
LINK = re.compile(r"\[([^\[\]]+)\]\((?:<([^>]+)>|([^\s)]+))(?:\s+\"[^\"]*\")?\)")
ALIAS = re.compile(r'<a name="([^"]+)"></a>')
CODE_SPAN = re.compile(r"`([^`]+)`")


def read_markdown(path):
    lines = []
    blocks = []
    fence = None
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        marker = FENCE.match(line)
        if fence is not None:
            if marker and marker[1][0] == fence[0] and len(marker[1]) >= len(fence) and not marker[2].strip():
                fence = None
            else:
                blocks[-1][2].append(line)
        elif marker:
            fence = marker[1]
            blocks.append((number, marker[2].strip(), []))
        else:
            lines.append((number, line))
    return lines, blocks


def anchors(lines):
    headings = set()
    custom = set()
    for _, line in lines:
        custom.update(ALIAS.findall(line))
        heading = HEADING.match(line)
        if heading:
            slug = "".join(
                char for char in heading[2].lower().replace(" ", "-")
                if char.isalnum() or char in "-_"
            )
            anchor = slug
            suffix = 1
            while anchor in headings:
                anchor = f"{slug}-{suffix}"
                suffix += 1
            headings.add(anchor)
    return headings | custom


def resolve(path, target):
    url = urlsplit(target)
    if url.scheme or url.netloc:
        return None
    relative = unquote(url.path)
    if relative.startswith("/"):
        destination = ROOT / relative.lstrip("/")
    else:
        destination = (path.parent / relative) if relative else path
    return destination.resolve(), unquote(url.fragment)


def check_links(pages, page_anchors):
    for path, lines in pages.items():
        for number, line in lines:
            for match in LINK.finditer(line):
                target = match[2] or match[3]
                link = resolve(path, target)
                if link is None:
                    continue
                destination, anchor = link
                if not destination.is_relative_to(ROOT) or not destination.exists():
                    yield f"{path.relative_to(ROOT)}:{number}: broken link {target}"
                elif anchor and destination.suffix == ".md":
                    if destination not in page_anchors:
                        page_anchors[destination] = anchors(read_markdown(destination)[0])
                    if anchor not in page_anchors[destination]:
                        yield f"{path.relative_to(ROOT)}:{number}: unknown anchor {target}"


def cli_help(binary, *arguments):
    return subprocess.check_output([str(binary), *arguments], text=True)


def help_section(help_text, heading):
    section = help_text.split(f"\n{heading}:\n", 1)[1]
    return re.split(r"^\S", section, maxsplit=1, flags=re.M)[0].strip("\n").splitlines()


def cli_entries(binary):
    root_help = cli_help(binary, "--help")
    signatures = {}
    for line in help_section(root_help, "Commands"):
        name = line.split()[0]
        help_text = cli_help(binary, "help", name)
        signatures[name] = re.search(r"^Usage: (.+)$", help_text, re.M)[1]

    for line in help_section(root_help, "Options"):
        flag = re.match(r"^\s+(?:-\w,\s+)?(--[\w-]+(?: <[^>]+>)?)", line)
        if flag:
            signature = flag[1]
            signatures[signature.split()[0]] = signature
    return signatures


def check_reference(pages, signatures):
    entries = {}
    entry = None
    for number, line in pages[REFERENCE]:
        match = re.fullmatch(r"### `([^`]+)`", line)
        if line.startswith("## "):
            entry = None
        elif match:
            name = match[1]
            if name in entries:
                yield f"CLI Reference:{number}: duplicate entry for {name}"
            entry = entries[name] = []
        elif entry is not None:
            entry.append(line)

    for name in sorted(signatures.keys() - entries.keys()):
        yield f"CLI Reference: missing entry for {name}"
    for name in sorted(entries.keys() - signatures.keys()):
        yield f"CLI Reference: stale entry for {name}"

    for name in sorted(signatures.keys() & entries.keys()):
        entry = entries[name]
        if f"`{signatures[name]}`" not in entry:
            yield f"CLI Reference: expected signature `{signatures[name]}`"
        if not any(
            link[0] == LEARN and link[1]
            for line in entry
            for match in LINK.finditer(line)
            if (link := resolve(REFERENCE, match[2] or match[3]))
        ):
            yield f"CLI Reference: {name} needs a link to a Learn heading"


def check_mentions(pages, signatures):
    guides = sorted((ROOT / "docs/guides").rglob("*.md"))
    for path in (ROOT / "README.md", LEARN, *guides):
        for number, line in pages[path]:
            for match in LINK.finditer(line):
                label = CODE_SPAN.fullmatch(match[1])
                name = mention_name(label[1], signatures) if label else None
                if name and resolve(path, match[2] or match[3]) != (REFERENCE, name):
                    yield f"{path.name}:{number}: link {name} to its CLI Reference entry"
            for mention in CODE_SPAN.findall(LINK.sub("", line)):
                name = mention_name(mention, signatures)
                if name:
                    yield f"{path.name}:{number}: link {name} to its CLI Reference entry"


def mention_name(mention, signatures):
    name = mention.removeprefix("dacpilot ").split(maxsplit=1)
    if name and name[0] in signatures:
        return name[0]


def check_examples(documents, binary):
    quick_start = "cargo run --bin dacpilot -- devices"
    readme = ROOT / "README.md"
    if not any(
        language == "sh" and quick_start in lines
        for _, language, lines in documents[readme][1]
    ):
        yield f"README.md: expected the checked Quick Start command: {quick_start}"
    elif not cli_help(binary, "devices").startswith("Registered DacPilot drivers ("):
        yield "CLI Quick Start: expected a list of registered drivers"

    for path, (_, blocks) in documents.items():
        for number, language, lines in blocks:
            if language == "text":
                continue
            location = f"{path.relative_to(ROOT)}:{number}"
            if language != "sh":
                yield f"{location}: no check for this example. Use text for output and data."
                continue
            result = subprocess.run(
                ["bash", "-n"], input="\n".join(lines), text=True, capture_output=True
            )
            if result.returncode:
                yield f"{location}: invalid shell example: {result.stderr.strip()}"


def check_urls(urls, base):
    recorded = set(MANIFEST.read_text(encoding="utf-8").splitlines())
    if recorded != urls:
        yield "Update docs/urls.txt with python3 scripts/check-docs.py --list-urls"
    if base:
        old_manifest = subprocess.run(
            ["git", "show", f"{base}:docs/urls.txt"], cwd=ROOT, text=True, capture_output=True
        )
        if old_manifest.returncode != 0:
            # The first revision with a manifest establishes the baseline.
            subprocess.run(["git", "cat-file", "-e", f"{base}^{{commit}}"], cwd=ROOT, check=True)
            return
        for url in sorted(set(old_manifest.stdout.splitlines()) - urls):
            yield f"Published address disappeared: {url}. Keep the page or add a heading alias."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, help="path to the compiled dacpilot executable")
    parser.add_argument("--base", help="compare published addresses against a Git revision")
    parser.add_argument("--list-urls", action="store_true", help="print current published addresses")
    args = parser.parse_args()
    published = [ROOT / "README.md", ROOT / "GLOSSARY.md", *sorted((ROOT / "docs").rglob("*.md"))]
    documents = {path: read_markdown(path) for path in [*published, ROOT / "AGENTS.md"]}
    pages = {path: lines for path, (lines, _) in documents.items()}
    page_anchors = {path: anchors(lines) for path, lines in pages.items()}
    urls = {str(path.relative_to(ROOT)) for path in published} | {
        f"{path.relative_to(ROOT)}#{anchor}" for path in published for anchor in page_anchors[path]
    }

    if args.list_urls:
        print("\n".join(sorted(urls)))
        return 0
    if args.cli is None:
        parser.error("--cli is required unless --list-urls is used")

    binary = args.cli.resolve()
    signatures = cli_entries(binary)
    errors = [
        *check_links(pages, page_anchors),
        *check_reference(pages, signatures),
        *check_mentions(pages, signatures),
        *check_examples(documents, binary),
        *check_urls(urls, args.base),
    ]
    if errors:
        print("\n".join(errors))
        return 1
    print(f"Checked {len(pages)} Markdown files, {len(urls)} published addresses, and {len(signatures)} CLI entries.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
