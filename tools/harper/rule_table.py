#!/usr/bin/env python3
"""Prints src/grammar/src/rules_table.rs from Harper's default_config.json and `harper-cli config`."""
import json
import re
import sys

groups = json.load(open(sys.argv[1], encoding="utf-8"))["settings"]
defaults = json.load(open(sys.argv[2], encoding="utf-8"))


def names(settings):
    for s in settings:
        kind, v = next(iter(s.items()))
        if kind == "Bool":
            yield v["name"]
        elif kind == "OneOfMany":
            yield from v["names"]
        else:
            yield from names(v["child"]["settings"])


def slug(label):
    words = re.findall(r"[A-Za-z]+", label)
    return words[0].lower() + "".join(w.capitalize() for w in words[1:])


rows, ids, seen = [], [], set()
for index, g in enumerate(groups):
    g = g["Group"]
    ids.append(slug(g["label"]))
    for name in names(g["child"]["settings"]):
        if name in seen or name not in defaults:
            sys.exit(f"rule {name}: twice, or not in {sys.argv[2]}")
        seen.add(name)
        rows.append((name, index, defaults[name]["default_value"]))
if seen != set(defaults):
    sys.exit(f"ungrouped rules: {sorted(set(defaults) - seen)}")

print("use crate::rules::Rule;\n")
print("pub(crate) const GROUP_IDS: &[&str] = &[")
for i in ids:
    print(f'    "{i}",')
print("];\n")
print("pub(crate) const RULES: &[Rule] = &[")
for name, index, on in sorted(rows):
    print("    Rule {")
    print(f'        name: "{name}",')
    print(f"        group: {index},")
    print(f"        on: {'true' if on else 'false'},")
    print("    },")
print("];")
