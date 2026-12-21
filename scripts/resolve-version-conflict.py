#!/usr/bin/env python3
"""Resolve version-bump-only merge conflicts (docs/specs/fde-multiplex.md 5.1).

Run with cwd inside a repo that has an in-progress conflicted merge. If EVERY
unmerged path is one of crates/<c>/Cargo.toml, crates/<c>/.claude-plugin/plugin.json,
.claude-plugin/marketplace.json, Cargo.lock AND every conflict hunk differs only
in the version line of a known crate, then for each affected crate the version is
set to max(all observed versions) with micro+1 in all four lockstep places and the
touched files are `git add`ed. Exit 0.

Fail closed (CLAUDE.md 3): anything not understood (no merge, git failure,
unparseable hunk, non-version difference, non x.y.z version, unknown crate, ambiguous
Cargo.lock) -> nonzero exit with a reason on stderr and NO file is modified.
All checks and all new contents are computed in memory first; files are written
only afterwards (with rollback of already written files if a write fails).
"""
import os
import re
import subprocess
import sys

VER = r"(\d+)\.(\d+)\.(\d+)"
CARGO_VER = re.compile(r'^version = "' + VER + r'"$')
JSON_VER = re.compile(r'^(\s*"version":\s*")' + VER + r'(",?)$')
NAME_TOML = re.compile(r'^name = "([^"]+)"$')
NAME_JSON = re.compile(r'^\s*"name":\s*"([^"]+)",?$')
MARKET = ".claude-plugin/marketplace.json"
LOCK = "Cargo.lock"


class Refuse(Exception):
    pass


def git(*args):
    try:
        r = subprocess.run(["git", *args], capture_output=True)
    except OSError as e:
        raise Refuse(f"cannot run git: {e}")
    if r.returncode != 0:
        raise Refuse(f"git {' '.join(args)} failed: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout


def strip(line):
    return line.rstrip("\r\n")


def parse(text, path):
    """-> list of ("text", [lines]) / ("hunk", ours, base, theirs)."""
    segs, cur = [], []
    state, ours, base, theirs = None, [], None, []
    for line in text.splitlines(keepends=True):
        s = strip(line)
        if s.startswith("<<<<<<<") and (len(s) == 7 or s[7] == " "):
            if state is not None:
                raise Refuse(f"{path}: nested conflict marker")
            if cur:
                segs.append(("text", cur))
            cur, state, ours, base, theirs = [], "o", [], None, []
        elif s.startswith("|||||||") and (len(s) == 7 or s[7] == " "):
            if state != "o":
                raise Refuse(f"{path}: unexpected base marker")
            state, base = "b", []
        elif s == "=======":
            if state not in ("o", "b"):
                raise Refuse(f"{path}: unexpected separator")
            state = "t"
        elif s.startswith(">>>>>>>") and (len(s) == 7 or s[7] == " "):
            if state != "t":
                raise Refuse(f"{path}: unexpected end marker")
            segs.append(("hunk", ours, base, theirs))
            state = None
        elif state == "o":
            ours.append(line)
        elif state == "b":
            base.append(line)
        elif state == "t":
            theirs.append(line)
        else:
            cur.append(line)
    if state is not None:
        raise Refuse(f"{path}: unterminated conflict hunk")
    if cur:
        segs.append(("text", cur))
    return segs


def view(segs, side):
    out = []
    for s in segs:
        if s[0] == "text":
            out.extend(s[1])
        else:
            out.extend(s[1] if side == "ours" else s[3])
    return out


def kind_of(path):
    if path == MARKET:
        return "market"
    if path == LOCK:
        return "lock"
    m = re.fullmatch(r"crates/([^/]+)/(Cargo\.toml|\.claude-plugin/plugin\.json)", path)
    if m:
        return "cargo" if m.group(2) == "Cargo.toml" else "plugin"
    return None


def get_cargo(lines):
    """-> (name, version, index) of [package] in a Cargo.toml line list."""
    sec = None
    name = ver = idx = None
    for i, l in enumerate(lines):
        s = strip(l)
        if s.startswith("["):
            sec = s
            continue
        if sec == "[package]":
            m = NAME_TOML.match(s)
            if m and name is None:
                name = m.group(1)
            m = CARGO_VER.match(s)
            if m and ver is None:
                ver, idx = s.split('"')[1], i
    return name, ver, idx


def get_plugin(lines):
    name = ver = idx = None
    for i, l in enumerate(lines):
        s = strip(l)
        m = NAME_JSON.match(s)
        if m and name is None:
            name = m.group(1)
        m = JSON_VER.match(s)
        if m and ver is None:
            ver, idx = ".".join(m.group(2, 3, 4)), i
    return name, ver, idx


XYZ = re.compile("^" + VER + "$")


def scan_market(lines):
    """Structural scan of marketplace.json. -> list of (name, version, index)
    for every plugin entry (object directly inside the top-level `plugins`
    array) that has exactly ONE direct "name" and ONE direct "version" string
    key, both belonging to that entry's own braces (brace depth, not line
    order). Nested "version" keys (deeper than the entry) are ignored. An
    entry that is unusable (missing/duplicate name or version, non x.y.z)
    contributes nothing, so a diff on its version line is refused."""
    text = "".join(lines)
    n = len(text)
    stack = []  # frames: [kind, key, expect]; kind in root/obj/arr/plugins/entry
    out = []
    cur = None
    line = 0
    i = 0
    last = None  # last string token (value, line)

    def top_expect():
        return stack[-1][0] in ("root", "obj", "entry") and stack[-1][2]

    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                if text[j] == "\\":
                    j += 1
                if j < n and text[j] == "\n":
                    raise Refuse("marketplace.json: newline inside string")
                j += 1
            if j >= n:
                raise Refuse("marketplace.json: unterminated string")
            val = text[i + 1:j]
            if stack and stack[-1][0] in ("root", "obj", "entry") and stack[-1][2]:
                if stack[-1][0] == "entry" and stack[-1][1] in ("name", "version"):
                    cur[stack[-1][1]].append((val, line))
                stack[-1][2] = False
            last = (val, line)
            i = j
        elif c == ":":
            if not stack or stack[-1][0] not in ("root", "obj", "entry") or last is None:
                raise Refuse("marketplace.json: unexpected ':'")
            stack[-1][1] = last[0]
            stack[-1][2] = True
        elif c in "{[":
            kind = "obj" if c == "{" else "arr"
            if stack:
                p = stack[-1]
                if p[0] == "root" and c == "[" and p[1] == "plugins" and p[2]:
                    kind = "plugins"
                elif p[0] == "plugins" and c == "{":
                    kind = "entry"
                    cur = {"name": [], "version": []}
                if p[0] in ("root", "obj", "entry"):
                    p[2] = False
            elif c == "{":
                kind = "root"
            stack.append([kind, None, False])
        elif c in "}]":
            if not stack:
                raise Refuse("marketplace.json: unbalanced brackets")
            kind = stack.pop()[0]
            if kind == "entry":
                if (len(cur["name"]) == 1 and len(cur["version"]) == 1
                        and XYZ.match(cur["version"][0][0])):
                    out.append((cur["name"][0][0], cur["version"][0][0], cur["version"][0][1]))
                cur = None
        elif c == ",":
            if stack and stack[-1][0] in ("root", "obj", "entry"):
                stack[-1][2] = False
        i += 1
    if stack:
        raise Refuse("marketplace.json: unbalanced brackets")
    return out


def scan_lock(lines):
    """Block-bounded scan of Cargo.lock. -> list of (name, version, index) for
    each [[package]] block with exactly one top-level name and version line."""
    out = []
    blk = None

    def close():
        if blk is not None and len(blk["n"]) == 1 and len(blk["v"]) == 1:
            out.append((blk["n"][0], blk["v"][0][0], blk["v"][0][1]))

    for i, l in enumerate(lines):
        s = strip(l)
        if s.startswith("["):
            close()
            blk = {"n": [], "v": []} if s == "[[package]]" else None
            continue
        if blk is None:
            continue
        m = NAME_TOML.match(s)
        if m:
            blk["n"].append(m.group(1))
        m = CARGO_VER.match(s)
        if m:
            blk["v"].append((s.split('"')[1], i))
    close()
    return out


def scan_entries(lines, kind):
    return scan_market(lines) if kind == "market" else scan_lock(lines)


def entries(lines, kind):
    """name -> (version, index) for each entry of marketplace / Cargo.lock.
    Duplicate names are returned as None (ambiguous)."""
    res = {}
    for name, ver, idx in scan_entries(lines, kind):
        res[name] = None if name in res else (ver, idx)
    return res


def line_owner(kind, lines, p):
    """Name of the crate that the line at index p belongs to (None if unknown)."""
    if kind == "cargo":
        return get_cargo(lines)[0]
    if kind == "plugin":
        return get_plugin(lines)[0]
    if kind == "lock":
        for i in range(p - 1, -1, -1):
            s = strip(lines[i])
            if s == "[[package]]":
                return None
            m = NAME_TOML.match(s)
            if m:
                return m.group(1)
        return None
    for i in range(p - 1, -1, -1):
        m = NAME_JSON.match(strip(lines[i]))
        if m:
            return m.group(1)
    return None


def is_version_line(kind, lines, p):
    s = strip(lines[p])
    if kind in ("cargo", "lock"):
        if not CARGO_VER.match(s):
            return False
        if kind == "cargo":
            return get_cargo(lines)[2] == p
        return True
    if not JSON_VER.match(s):
        return False
    if kind == "plugin":
        return get_plugin(lines)[2] == p
    return True


def check_hunks(path, kind, segs):
    """Validate every hunk differs only in version line(s). -> set of crate names."""
    names = set()
    ours_lines = view(segs, "ours")
    idxmap = {}
    if kind in ("market", "lock"):
        idxmap = {idx: name for name, _v, idx in scan_entries(ours_lines, kind)}
    pos = 0  # index into ours_lines of the current segment start
    nhunks = 0
    for s in segs:
        if s[0] == "text":
            pos += len(s[1])
            continue
        nhunks += 1
        _, o, b, t = s
        if len(o) != len(t):
            raise Refuse(f"{path}: hunk sides differ in length (not version-only)")
        for k, (lo, lt) in enumerate(zip(o, t)):
            if lo == lt:
                continue
            p = pos + k
            if kind in ("market", "lock"):
                if p not in idxmap:
                    raise Refuse(f"{path}: differing line {strip(lo)!r} is not the exact version line of a named entry")
            elif not (is_version_line(kind, ours_lines, p)):
                raise Refuse(f"{path}: hunk differs in a non-version line: {strip(lo)!r} vs {strip(lt)!r}")
            if kind in ("cargo", "lock"):
                mo, mt = CARGO_VER.match(strip(lo)), CARGO_VER.match(strip(lt))
            else:
                mo, mt = JSON_VER.match(strip(lo)), JSON_VER.match(strip(lt))
            if not mo or not mt:
                raise Refuse(f"{path}: differing line is not an x.y.z version line")
            if kind in ("plugin", "market"):
                if mo.group(1) != mt.group(1) or mo.group(5) != mt.group(5):
                    raise Refuse(f"{path}: version line differs beyond the version")
            if lo.endswith("\r\n") != lt.endswith("\r\n"):
                raise Refuse(f"{path}: line endings differ")
            owner = idxmap[p] if kind in ("market", "lock") else line_owner(kind, ours_lines, p)
            if owner is None:
                raise Refuse(f"{path}: cannot determine which crate the version line belongs to")
            names.add(owner)
        pos += len(o)
    if nhunks == 0:
        raise Refuse(f"{path}: unmerged but no conflict hunk found")
    return names


def vtuple(v):
    return tuple(int(x) for x in v.split("."))


def set_line(line, kind, new):
    end = line[len(strip(line)):]
    s = strip(line)
    if kind in ("cargo", "lock"):
        return f'version = "{new}"' + end
    m = JSON_VER.match(s)
    return m.group(1) + new + m.group(5) + end


def main():
    root = git("rev-parse", "--show-toplevel").decode().strip()
    if not root:
        raise Refuse("cannot determine repo root")
    os.chdir(root)
    git("rev-parse", "-q", "--verify", "MERGE_HEAD")  # nonzero -> Refuse (no merge)
    raw = git("diff", "--name-only", "--diff-filter=U", "-z")
    paths = [p.decode("utf-8", "strict") for p in raw.split(b"\0") if p]
    if not paths:
        raise Refuse("no unmerged paths")
    for p in paths:
        if kind_of(p) is None:
            raise Refuse(f"unmerged path outside the lockstep version files: {p}")

    def read(path):
        try:
            with open(path, "rb") as f:
                return f.read().decode("utf-8")
        except (OSError, UnicodeDecodeError) as e:
            raise Refuse(f"cannot read {path}: {e}")

    # parse conflicted files, validate hunks
    parsed, affected = {}, set()
    for p in paths:
        segs = parse(read(p), p)
        affected |= check_hunks(p, kind_of(p), segs)
        parsed[p] = segs

    def segs_of(path):
        if path in parsed:
            return parsed[path]
        text = read(path)
        segs = parse(text, path)
        if any(s[0] == "hunk" for s in segs):
            raise Refuse(f"{path}: has conflict markers but is not unmerged")
        return segs

    # registry: crate name (Cargo.toml or plugin.json) -> dir
    registry = {}
    for d in sorted(os.listdir("crates")) if os.path.isdir("crates") else []:
        cp = f"crates/{d}/Cargo.toml"
        pp = f"crates/{d}/.claude-plugin/plugin.json"
        if os.path.isfile(cp):
            n = get_cargo(view(segs_of(cp), "ours"))[0]
            if n:
                registry.setdefault(n, d)
        if os.path.isfile(pp):
            n = get_plugin(view(segs_of(pp), "ours"))[0]
            if n:
                registry.setdefault(n, d)
    dirs = set()
    for n in affected:
        if n not in registry:
            raise Refuse(f"version line belongs to unknown crate/plugin {n!r}")
        dirs.add(registry[n])
    if not dirs:
        raise Refuse("no affected crate found")

    new_text = {}  # path -> list of lines
    for d in sorted(dirs):
        cp = f"crates/{d}/Cargo.toml"
        pp = f"crates/{d}/.claude-plugin/plugin.json"
        if not os.path.isfile(cp):
            raise Refuse(f"{cp} missing")
        cname = get_cargo(view(segs_of(cp), "ours"))[0]
        pname = None
        if os.path.isfile(pp):
            pname = get_plugin(view(segs_of(pp), "ours"))[0]
        # collect every observed version
        seen = []
        for side in ("ours", "theirs"):
            v = get_cargo(view(segs_of(cp), side))[1]
            if v is None:
                raise Refuse(f"{cp}: no [package] version")
            seen.append(v)
            if os.path.isfile(pp):
                v = get_plugin(view(segs_of(pp), side))[1]
                if v is None:
                    raise Refuse(f"{pp}: no version")
                seen.append(v)
            for path, kind, nm in ((MARKET, "market", pname), (LOCK, "lock", cname)):
                if nm is None or not os.path.isfile(path):
                    continue
                ent = entries(view(segs_of(path), side), kind)
                if nm in ent:
                    if ent[nm] is None:
                        raise Refuse(f"{path}: ambiguous duplicate entry for {nm!r}")
                    seen.append(ent[nm][0])
        top = max(seen, key=vtuple)
        a, b, c = vtuple(top)
        new = f"{a}.{b}.{c + 1}"

        def apply(path, kind, nm):
            if path not in new_text:
                new_text[path] = list(view(segs_of(path), "ours"))
            lines = new_text[path]
            if kind == "cargo":
                idx = get_cargo(lines)[2]
            elif kind == "plugin":
                idx = get_plugin(lines)[2]
            else:
                ent = entries(lines, kind)
                if nm not in ent:
                    return
                if ent[nm] is None:
                    raise Refuse(f"{path}: ambiguous duplicate entry for {nm!r}")
                idx = ent[nm][1]
            if idx is None:
                raise Refuse(f"{path}: no version line to update")
            lines[idx] = set_line(lines[idx], kind, new)

        apply(cp, "cargo", cname)
        if os.path.isfile(pp):
            apply(pp, "plugin", pname)
        if pname and os.path.isfile(MARKET):
            apply(MARKET, "market", pname)
        if os.path.isfile(LOCK):
            apply(LOCK, "lock", cname)

    # every conflicted path must have been rewritten (otherwise markers remain)
    for p in paths:
        if p not in new_text:
            raise Refuse(f"{p}: not rewritten")
    for p, lines in new_text.items():
        for l in lines:
            s = strip(l)
            if s.startswith(("<<<<<<<", ">>>>>>>", "|||||||")) or s == "=======":
                raise Refuse(f"{p}: conflict marker would remain")

    # all checks passed: write, with rollback on failure
    originals = {}
    try:
        for p, lines in new_text.items():
            with open(p, "rb") as f:
                originals[p] = f.read()
            with open(p, "wb") as f:
                f.write("".join(lines).encode("utf-8"))
        git("add", "--", *new_text.keys())
    except (OSError, Refuse) as e:
        for p, data in originals.items():
            try:
                with open(p, "wb") as f:
                    f.write(data)
            except OSError:
                pass
        raise Refuse(f"write/stage failed, rolled back: {e}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Refuse as e:
        print(f"resolve-version-conflict: refuse: {e}", file=sys.stderr)
        sys.exit(1)
    except Exception as e:  # fail closed: unexpected = not resolved
        print(f"resolve-version-conflict: refuse (internal error): {e!r}", file=sys.stderr)
        sys.exit(2)
