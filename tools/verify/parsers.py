#!/usr/bin/env python3
"""Adds the parser dump to a scratch checkout, as innertube/verify_dump.blood: parsers.py CHECKOUT"""
import glob
import os
import re
import sys

checkout = sys.argv[1]
template = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "parsers.blood.in")).read()
# Types of innertube that the dump prints. It prints those of model too.
SHOWN = {"CollectionPage", "Format", "HomePage", "SearchPage", "Tracking", "WatchNext", "WriteCheck"}


def sources(package):
    paths = sorted(glob.glob(f"{checkout}/{package}/**/*.blood", recursive=True))
    return {p: open(p).read() for p in paths if not p.endswith("_tests.blood")}


def derive_show(text, names):
    def add(m):
        derives, declaration, name = m.groups()
        if names and name not in names:
            return m[0]
        traits = re.findall(r"[\w.]+", derives[len("@derive("):]) if derives else []
        if not {"Show", "std.Show"} & set(traits):
            traits.append("std.Show")
        return f"@derive({', '.join(traits)})\n{declaration}{name}"
    return re.sub(r"^(@derive\([^)]*\)\n)?((?:pub |priv )?(?:struct|enum) )(\w+)", add, text, flags=re.M)


innertube = sources("innertube")
functions = dict(re.findall(r"^(?:pub |priv )?fn (\w+)[^(]*\(([^)]*)", "\n".join(innertube.values()), re.M))


def has(need):
    name, _, parameters = need.partition("(")
    return name in functions and parameters in functions[name]


for package, names in ((sources("model"), None), (innertube, SHOWN)):
    for path, text in package.items():
        shown = derive_show(text, names)
        if shown != text:
            open(path, "w").write(shown)

head, *blocks = re.split(r"^//@ ", template, flags=re.M)
tail = blocks.pop().removeprefix("end\n")
kinds = {}
for block in blocks:
    header, body = block.split("\n", 1)
    name, needs = re.fullmatch(r"kind (\S+) needs (.+)", header).groups()
    if name not in kinds and all(map(has, re.findall(r"\w+(?:\(\w+:(?: [\w.]*\.\w+| str)?)?", needs))):
        kinds[name] = body

text = head
for i, body in enumerate(kinds.values()):
    text += f"priv fn kind_{i}(text: str) needs {{ std.sys.Stdio }} fails {{ Error }} {{\n{body}}}\n\n"
text += "priv fn run_kind(kind: str, text: str) needs { std.sys.Stdio } fails { Error } {\n"
text += "".join(f'    if kind == "{name}" {{ kind_{i}(text)? }}\n' for i, name in enumerate(kinds)) + "}\n"
text += tail.replace("KINDS", "[" + ", ".join(f'"{k}"' for k in kinds) + "]")
open(f"{checkout}/innertube/verify_dump.blood", "w").write(text)
