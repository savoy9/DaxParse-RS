"""Render the binding interfaces from verified release or source-build archives."""

import argparse
import ast
from pathlib import Path
from tarfile import open as open_tar
from zipfile import ZipFile


def signature(fn):
    result = f" -> {ast.unparse(fn.returns)}" if fn.returns else ""
    return f"def {fn.name}({ast.unparse(fn.args)}){result}: ..."


def instance_fields(init):
    """Include direct assignments like self.code = code and tuple unpacking in Fact."""
    types = {arg.arg: ast.unparse(arg.annotation) for arg in init.args.args if arg.annotation}
    for stmt in init.body:
        if not isinstance(stmt, ast.Assign) or len(stmt.targets) != 1:
            continue
        target, value = stmt.targets[0], stmt.value
        pairs = [(target, value)]
        if isinstance(target, ast.Tuple) and isinstance(value, ast.Tuple):
            pairs = zip(target.elts, value.elts)
        for field, param in pairs:
            if (isinstance(field, ast.Attribute) and ast.unparse(field.value) == "self"
                    and not field.attr.startswith("_") and isinstance(param, ast.Name)
                    and param.id in types):
                yield f"{field.attr}: {types[param.id]}"


def public_declarations(source):
    """Read annotated Python interfaces without importing the platform-specific wheel."""
    declarations = []
    private_bases = {}
    for node in ast.parse(source).body:
        if (isinstance(node, ast.Assign) and isinstance(node.value, ast.Call)
                and ast.unparse(node.value.func) == "TypeVar"):
            declarations.append(ast.unparse(node))
        elif isinstance(node, ast.FunctionDef) and not node.name.startswith("_"):
            declarations.append(signature(node))
        elif isinstance(node, ast.ClassDef):
            bases = []
            members = []
            for base in map(ast.unparse, node.bases):
                if base in private_bases:
                    members.extend(private_bases[base])
                else:
                    bases.append(base)
            overloads = set()
            for item in node.body:
                if isinstance(item, ast.AnnAssign) and not ast.unparse(item.target).startswith("_"):
                    members.append(ast.unparse(item))
                elif isinstance(item, ast.FunctionDef) and item.name == "__init__":
                    members.extend(instance_fields(item))
                elif isinstance(item, ast.FunctionDef) and (
                    not item.name.startswith("_") or item.name in {"__getitem__", "__iter__", "__len__"}
                ):
                    decorators = [ast.unparse(d) for d in item.decorator_list]
                    if "overload" in decorators:
                        overloads.add(item.name)
                    elif item.name in overloads:
                        continue
                    members.extend("@" + d for d in decorators)
                    members.append(signature(item))
            # Show inherited public members on Token, Trivia and NodeView, not private classes.
            if node.name.startswith("_"):
                private_bases[node.name] = members
                continue
            parents = f"({', '.join(bases)})" if bases else ""
            body = "\n    ".join(members) or "..."
            declarations.append(f"class {node.name}{parents}:\n    {body}")
    return "\n\n".join(declarations)


docs = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--source", type=Path, metavar="DIR", help="use freshly built packages instead of the cookbook release")
args = parser.parse_args()
if args.source:
    assets = args.source
    archive, = assets.glob("daxparse-wasm-*.tgz")
    version = archive.name.removeprefix("daxparse-wasm-").removesuffix(".tgz")
    title = f"v{version} source build"
    instruction = "with `--source DIR` pointing to the freshly built npm archive and wheel"
    destination = docs / "source-signatures.md"
else:
    assets = docs.parent / "target" / "cookbook"
    version = "0.3.0"
    archive = assets / f"daxparse-wasm-{version}.tgz"
    title = f"v{version}"
    instruction = "after the cookbook download"
    destination = docs / "signatures.md"

with open_tar(archive) as package:
    typescript = package.extractfile("package/dist/index.d.ts").read().decode()

modules = ("syntax", "editor", "text")
interfaces = set()
for wheel in assets.glob(f"dax_parse-{version}-*.whl"):
    with ZipFile(wheel) as package:
        # The Windows wheel uses CRLF; compare declarations, not checkout line endings.
        stub = package.read("dax_parse/__init__.pyi").decode().replace("\r\n", "\n")
        signatures = [public_declarations(package.read(f"dax_parse/{m}.py")) for m in modules]
        interfaces.add((stub, *signatures))
if len(interfaces) != 1:
    raise ValueError("Expected matching Python declarations from at least one wheel")
stub, *submodules = interfaces.pop()

output = f"""# Binding signatures ({title})

[API guide and Rust reference](api.md) · [Cookbook](../examples/cookbook/README.md)

Generated by `python docs/generate_signatures.py` {instruction}.
Do not edit by hand.

## TypeScript

`@daxparse/wasm` — `dist/index.d.ts`

```ts
{typescript.rstrip()}
```

## Python

`dax_parse` — `__init__.pyi`. The stub uses `...` for defaults;
see the [Python guide](api.md#python) for runtime behavior.

```python
{stub.rstrip()}
```

The following sections show annotated members and functions from the wheel,
not constructors or implementation details. Obtain views and cursors from a
[document](documents.md). Read `DocumentError.code` for failures and
`Fact.confidence` and `Fact.value` for [editor results](editor.md).
"""
for module, declarations in zip(modules, submodules):
    output += f"""
### dax_parse.{module}

```python
{declarations}
```
"""
destination.write_bytes(output.replace("\r\n", "\n").encode())
