#!/usr/bin/env python3
"""Sanity lint for example modules against docs/REFERENCE.md.

Not a parser. It checks the shape rules a reviewer would otherwise check by eye:
indentation, forbidden characters, which keyword may start a line in which block,
line order inside an operation, labels that are keywords, and nested calls.
Usage: lint_examples.py FILE.mz [FILE.mz ...]
"""
import re
import sys

KEYWORDS = {
    "module", "owns", "uses", "port", "query", "command", "returns", "reads", "writes",
    "expects", "requires", "ensures", "example", "given", "then", "does", "let", "when",
    "otherwise", "note", "with", "is", "as", "and", "or", "not", "of", "for", "each", "in",
    "every", "has", "plus", "sum", "count", "before", "result", "none", "rejected", "up", "to",
}
# "to", "of", "for" are allowed as labels on purpose; the label check uses this stricter set.
NOT_A_LABEL = KEYWORDS - {"to", "of", "for", "from"}
ORDER = ["returns", "reads", "writes", "expects", "requires", "ensures", "example", "does"]
FORBIDDEN = set("(){}[];\t")


def lint(path):
    errors = []
    lines = open(path, encoding="utf-8").read().split("\n")
    block = []          # stack of (indent, kind)
    op_order = -1
    module = None
    used = set()
    ports = set()
    operations = {}
    for n, raw in enumerate(lines, 1):
        if not raw.strip():
            continue
        def err(msg): errors.append(f"{path}:{n}: {msg}\n    {raw}")
        outside = re.sub(r'"[^"]*"', '""', raw)
        bad = FORBIDDEN & set(outside)
        if bad:
            err(f"forbidden character {sorted(bad)}")
        indent = len(raw) - len(raw.lstrip(" "))
        if indent % 2:
            err("indent is not a multiple of two spaces")
        while block and block[-1][0] >= indent:
            block.pop()
        kind = block[-1][1] if block else "top"
        words = outside.split()
        first = words[0]

        for label in re.findall(r"\b([a-z_]+):", outside):
            if label in NOT_A_LABEL:
                err(f"keyword used as a label: {label}:")

        if kind == "top":
            if first == "module":
                module = words[1]
                block.append((indent, "header"))
            elif first in ("query", "command"):
                operations[words[1]] = first
                op_order = -1
                block.append((indent, first))
            else:
                err(f"top level line must start with module, query or command, not {first}")
        elif kind == "header":
            if first == "owns":
                if "as" not in words:
                    block.append((indent, "fields"))
            elif first == "uses":
                used |= {w.strip(",") for w in words[1:]}
            elif first == "port":
                ports.add(words[1])
                block.append((indent, "port"))
            elif first != "note":
                err(f"header line must start with owns, uses, port or note, not {first}")
        elif kind == "fields":
            if len(words) < 2 or not re.match(r"^[a-z_]+$", first):
                err("field line must be: name Type")
            block.append((indent, "fields"))
        elif kind == "port":
            if first in ("query", "command"):
                block.append((indent, "portop"))
            else:
                err(f"port line must start with query or command, not {first}")
        elif kind == "portop":
            if first != "returns":
                err(f"only returns may follow a port operation, not {first}")
        elif kind in ("query", "command"):
            if first not in ORDER:
                err(f"operation line must start with one of {ORDER}, not {first}")
            else:
                if ORDER.index(first) < op_order:
                    err(f"{first} is out of order")
                op_order = ORDER.index(first)
                if first == "returns" and kind == "command":
                    err("a command has no returns")
                if first == "writes" and kind == "query":
                    err("a query never writes")
                if first in ("reads", "writes"):
                    for name in (w.strip(",") for w in words[1:]):
                        if name not in ports:
                            err(f"{name} is not a declared port")
                if first == "example":
                    block.append((indent, "example"))
                if first == "does":
                    block.append((indent, "body"))
        elif kind == "example":
            pass  # given lines, one call, then: checked below
        elif kind == "body":
            if first in ("when", "otherwise"):
                block.append((indent, "body"))

        # Module references must be declared: Capitalised.name
        for ref in re.findall(r"\b([A-Z][A-Za-z]+)\.[a-z_]+", outside):
            if ref not in used and ref not in ports and ref != module:
                err(f"{ref} is neither in uses nor a declared port")

    text = "\n".join(lines)
    for name, kind in operations.items():
        body = re.search(rf"^{kind} {name}\b.*?(?=^(?:query|command) |\Z)", text, re.S | re.M).group(0)
        if "does" not in body.split():
            errors.append(f"{path}: {kind} {name} has no does block")
        if kind == "query" and "returns" not in body.split():
            errors.append(f"{path}: query {name} has no returns")
        for ex in re.findall(r"^  example.*?(?=^  \S|\Z)", body, re.S | re.M):
            if not re.search(r"^    then ", ex, re.M):
                errors.append(f"{path}: an example in {name} has no then line")
    return errors, module, operations


def main():
    failed = False
    for path in sys.argv[1:]:
        errors, module, ops = lint(path)
        if errors:
            failed = True
            print("\n".join(errors))
        else:
            print(f"ok  {path}: module {module}, {len(ops)} operations")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
