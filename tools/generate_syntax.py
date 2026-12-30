"""Generate typed projections from the direct-child inventory, not the grammar."""
from pathlib import Path
import argparse
import re
import subprocess

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--check", action="store_true")
args = parser.parse_args()
for file in ("documents.tsv", "splices.tsv"):
    fixture = root / "fixtures" / file
    packaged = root / "crates/dax-core/fixtures" / file
    if args.check:
        if fixture.read_bytes() != packaged.read_bytes():
            raise SystemExit("Stale document fixtures")
    else:
        packaged.write_bytes(fixture.read_bytes())

names = "IdentifierName QuotedName BracketedName QualifiedName DottedName".split()
generic = """
ArgumentList
ParameterList ParameterTypeClause
TypeHint SubtypeHint PassingModeHint DefaultValueClause
SkippedTokens MissingExpression UnknownStatement
""".split()

# index is a direct child (negative from end); nested paths follow required
# wrapper nodes. Optional and list roles retain recovery nodes, not sentinels.
roles = {
    "ExpressionCompilationUnit": ("ExpressionUnit", [("body", "NodeView", -2)]),
    "VisualCalculationCompilationUnit": ("VisualCalculation", [("body", "NodeView", -2)]),
    "UdfBodyCompilationUnit": ("UdfBody", [("body", "Lambda", 0)]),
    "FormulaDefinitionCompilationUnit": ("FormulaDefinition", [("target", "Name?", -4), ("body", "NodeView", -2)]),
    "QueryCompilationUnit": ("Query", [("statements", "NodeView*", "Statement"),
                                       ("define", "Define?", "DefineSection"),
                                       ("shape", "VisualShape?", "VisualShapeClause"),
                                       ("evaluations", "Evaluate*", "EvaluateStatement")]),
    "DefineSection": ("Define", [("definitions", "NodeView*", "")]),
    "EvaluateStatement": ("Evaluate", [("table", "NodeView", 1), ("shape", "VisualShape?", "VisualShapeClause"),
                                       ("order_by", "OrderBy?", "OrderByClause"), ("start_at", "StartAt?", "StartAtClause")]),
    "OrderByClause": ("OrderBy", [("items", "OrderItem*", "OrderByItem")]),
    "OrderByItem": ("OrderItem", [("expression", "NodeView", 0), ("direction", "Token?", 1)]),
    "StartAtClause": ("StartAt", [("expressions", "NodeView*", "")]),
    "VisualShapeClause": ("VisualShape", [("axes", "Axis*", "VisualAxisClause"),
                                         ("densify", "Densify?", "VisualDensifyClause")]),
    "VisualAxisClause": ("Axis", [("axis", "NodeView", 1), ("groups", "Group*", "VisualGroupClause"),
                                  ("totals", "Total*", "VisualTotalClause"), ("order_by", "OrderBy?", "OrderByClause")]),
    "VisualGroupClause": ("Group", [("expressions", "NodeView*", "")]),
    "VisualTotalClause": ("Total", [("expressions", "NodeView*", "")]),
    "VisualDensifyClause": ("Densify", [("expression", "NodeView", 1)]),
    "AxisPair": ("AxisPair", [("rows_first", "Keyword", (0, "ROWS"))]),
    "SortDirection": ("SortDirection", [("descending", "Keyword", (0, "DESC")),
                                        ("blanks_first", "Keyword", (2, "FIRST"))]),
    "VariableExpression": ("Variables", [("declarations", "Variable*", "VariableDeclaration"),
                                         ("return_clause", "Return", -1)]),
    "VariableDeclaration": ("Variable", [("name", "Token", 1), ("initializer", "NodeView", 3)]),
    "QueryVariableDefinition": ("QueryVariable", [("name", "Token", 1), ("initializer", "NodeView", 3)]),
    "ReturnClause": ("Return", [("expression", "NodeView", 1)]),
    "LambdaExpression": ("Lambda", [("open", "Token", (0, 0)), ("parameters", "Parameter[]", 0),
                                    ("close", "Token", (0, -1)), ("body", "NodeView", 2)]),
    "Parameter": ("Parameter", [("name", "Token", 0), ("hints", "NodeView*", "ParameterTypeClause/children"),
                                ("default_value", "NodeView?", "DefaultValueClause/1")]),
    "MeasureDefinition": ("Measure", [("name", "Name", 1), ("initializer", "NodeView", 3),
                                      ("annotations", "Annotation*", "DefinitionAnnotation")]),
    "FunctionDefinition": ("Function", [("name", "Name", 1), ("body", "Lambda", 3),
                                        ("annotations", "Annotation*", "DefinitionAnnotation")]),
    "DefinitionAnnotation": ("Annotation", [("name", "Token", 0), ("value", "NodeView", 2)]),
    "CallExpression": ("Call", [("callee", "Name", 0), ("open", "Token", (1, 0)),
                                ("arguments", "Argument[]", 1), ("close", "Token", (1, -1))]),
    "LiteralExpression": ("Literal", [("literal", "Token", 0)]),
    "VariationExpression": ("Variation", [("base", "Name", 0), ("dot", "Token", 1), ("suffix", "Name", 2)]),
    "PrefixUnaryExpression": ("Unary", [("operator", "Token", 0), ("operand", "NodeView", 1)]),
    "ParenthesizedExpression": ("Parentheses", [("open", "Token", 0), ("expression", "NodeView", 1),
                                                ("close", "Token", 2)]),
}
for kind in ["Column", "Table", "MParameter", "Entity"]:
    roles[kind + "Definition"] = (kind + "Definition", roles["MeasureDefinition"][1])
roles["TableDefinition"] = ("TableDefinition", roles["MeasureDefinition"][1] +
                            [("shape", "VisualShape?", "VisualShapeClause")])
for kind in ["Row", "Table"]:
    roles[kind + "ConstructorExpression"] = (kind + "Constructor", [
        ("open", "Token", 0), ("elements", "NodeView[]", None), ("close", "Token", -1)])
for kind in ["Binary", "Membership"]:
    roles[kind + "Expression"] = (kind, [("left", "NodeView", 0), ("operator", "Token", 1), ("right", "NodeView", 2)])
classes = {kind: cls for kind, (cls, _) in roles.items()}
classes.update(dict.fromkeys(names, "Name"))
classes.update(dict.fromkeys(["Argument", "OmittedArgument"], "Argument"))

source = (root / "crates/dax-core/src/kinds.rs").read_text()
enum = source.split("pub enum NodeKind {")[1].split("}")[0]
kinds = dict(re.findall(r"(\w+) = (\d+)", enum))
if sorted(kinds) != sorted(list(classes) + generic):
    raise SystemExit("Assign each NodeKind exactly one syntax projection")


def update(path, comment, body):
    file = root / path
    text = file.read_text(encoding="utf8")
    begin, end = (f"{comment} {s} generated syntax" for s in ("BEGIN", "END"))
    result = text[:text.index(begin) + len(begin)] + "\n" + "\n".join(body) + "\n" + text[text.index(end):]
    if result != text:
        if args.check:
            raise SystemExit(f"Stale syntax projections: {path}")
        file.write_text(result, encoding="utf8", newline="\n")


def camel(name):
    first, *tail = name.split("_")
    return first + "".join(s.title() for s in tail)


def js_type(name):
    return {"Name": "LiveName", "Token": "TokenView"}.get(name, name)


def project(role, ty, path):
    if ty == "Keyword":
        index, word = path
        return ("bool", f'self.token({index}).text().eq_ignore_ascii_case("{word}")',
                "bool", f'self._token({index}).text.upper() == "{word}"',
                "boolean", f"this.token({index}).text.toUpperCase() === '{word}'")
    if ty == "Token?":
        return ("Option<TokenView<'a>>", f"(self.width() > {path}).then(|| self.token({path}))",
                "Optional[Token]", f"self._token({path})", "TokenView | undefined", f"this.optionalToken({path})")
    if ty == "Name?":
        return ("Option<Name<'a>>", "(self.width() >= 4).then(|| Name(self.node(self.width()-4)))",
                "Optional[Name]", "self._node(-4)", "LiveName | undefined", "this.targetName()")
    if ty.endswith(("*", "?")):
        item = ty[:-1]
        kind, _, nested = path.partition("/")
        rs = "self.children()"
        py = "self.children"
        ts = "this.children"
        if kind == "Statement":
            rs += ".filter(|n| matches!(n.kind(), NodeKind::EvaluateStatement | NodeKind::UnknownStatement))"
            py, ts = "self._direct(4)", "this.direct(4)"
        elif kind:
            rs += f".filter(|n| n.kind() == NodeKind::{kind})"
            py = f"self._direct({kinds[kind]})"
            ts = f"this.direct({kinds[kind]})"
        if nested == "children":
            rs += ".flat_map(|n| n.children())"
            py = f"(v for n in {py} for v in n.children)"
            ts = f"this.nested({ts})"
        if item != "NodeView":
            rs += f".map({item})"
            ts = f"this.typed({ts}, {item})"
        if ty.endswith("*"):
            return (f"impl Iterator<Item = {item}<'a>> + 'a", rs, f"Iterator[{item}]", py,
                    f"IterableIterator<{item}>", ts)
        if nested:
            rs += f".map(|n| n.node({nested}))"
            py = f"(n._node({nested}) for n in {py})"
            ts = f"this.nested({ts})"
        return (f"Option<{item}<'a>>", rs + ".next()", f"Optional[{item}]", f"next({py}, None)",
                f"{item} | undefined", f"first({ts})")
    parts = list(path) if isinstance(path, tuple) else [path]
    index = parts.pop()
    rs, py, ts = "self.0", "self", "this"
    for pos in parts:
        rs += f".node({pos})"
        py += f"._node({pos})"
        ts += f".node({pos})"
    if ty.endswith("[]"):
        item = ty[:-2]
        if index is not None:
            rs += f".node({index})"
            py += f"._node({index})"
            ts += f".node({index})"
        cast = "core::convert::identity" if item == "NodeView" else item
        js = "n => n" if item == "NodeView" else f"n => {{ if (!(n instanceof {item})) throw new Error('Expected {item}'); return n; }}"
        return (f"Separated<'a, {item}<'a>>", f"Separated {{ list: {rs}, cast: {cast} }}",
                f"Separated[{item}]", f"Separated({py})", f"Separated<{item}>", f"this.separated({js}, {ts})")
    method = "token" if ty == "Token" else "node"
    pos = str(index) if index >= 0 else f"{rs}.width() - {-index}"
    rs += f".{method}({pos})"
    py += f"._{method}({index})"
    ts = f"this.{method}({index}{'' if ts == 'this' else ', ' + ts})"
    if ty == "Name":
        rs, ts = f"Name({rs})", f"asName({ts})"
    elif ty not in ("Token", "NodeView"):
        rs, ts = f"{ty}({rs})", f"this.cast({ts}, {ty})"
    return (f"{'TokenView' if ty == 'Token' else ty}<'a>", rs, ty, py, js_type(ty), ts)


rs = ["// Generated by tools/generate_syntax.py.", "use super::*;",
      "projection!(Argument, Argument | OmittedArgument);"]
py, ts = [], []
named = ["Name", "ReferenceUse", "CallExpression"] + names
named_classes = ["Name", "ReferenceUse", "Call"]
for kind, (cls, fields) in roles.items():
    rs += [f"projection!({cls}, {kind});", f"impl<'a> {cls}<'a> {{"]
    py += [f"class {cls}(NodeView):"]
    ts += [f"class {cls} extends LiveNode {{"]
    for role, ty, path in fields:
        rt, rv, pt, pv, jt, jv = project(role, ty, path)
        rs += [f"pub fn {role}(self) -> {rt} {{ {rv} }}"]
        py += ["    @property", f"    def {role}(self) -> {pt}:", f"        return {pv}", ""]
        ts += [f"    get {camel(role)}(): {jt} {{ return {jv}; }}"]
    rs += ["}"]
    if any(role == "name" for role, _, _ in fields):
        named.append(kind)
        named_classes.append(cls)
        value = "self.name().value_text()" if fields[0][1] == "Token" else \
            "self.doc.arena().decoded_name(self.name().id, self.doc.source()).unwrap()"
        rs += [f"impl Named for {cls}<'_> {{ fn name(&self) -> Cow<'_,str> {{ {value.replace('self.name()', '(*self).name()')} }} }}"]
    py += [""]
    ts += ["}", ""]
generated = root / "crates/dax-core/src/syntax/generated.rs"
rust = subprocess.run(["rustfmt", "--edition", "2024"], input="\n".join(rs), text=True,
                      capture_output=True, check=True).stdout
if args.check:
    if generated.read_text() != rust:
        raise SystemExit("Stale Rust projections")
else:
    generated.write_text(rust, newline="\n")
py += ["_filters = {NodeView: 0, Name: 1, ReferenceUse: 2, Argument: 3,"]
py += [f"            {cls}: {kinds[kind]}," for kind, (cls, _) in roles.items()]
py += ["            }", "_named = {" + ", ".join(named_classes) + "}", "_kinds = {"]
ts += ["export type {", *(f"    {cls}," for cls, _ in roles.values()), "};", "",
       "export interface SyntaxMap {", "    Name: LiveName;", "    ReferenceUse: ReferenceUse;"]
for kind, number in kinds.items():
    cls = classes.get(kind, "NodeView")
    py.append(f'    {number}: ("{kind}", {cls}),')
    ts.append(f"    {kind}: {js_type(cls)};")
py.append("}")
ts.extend(["}", "const filters = new Map<string, number>([", "    ['Name', 1], ['ReferenceUse', 2],"])
ts.extend(f"    ['{kind}', {number}]," for kind, number in kinds.items())
ts.extend(["]);", "const constructors = new Map<string, typeof LiveNode>(["])
ts.extend(f"    ['{kind}', {js_type(cls)}]," for kind, cls in classes.items())
ts.extend(["]);", "type NamedKind = " + " | ".join(map(repr, named)) + ";",
           f"const namedKinds = new Set<string>({named!r});"])
update("crates/dax-py/python/dax_parse/syntax.py", "#", py)
update("packages/dax-wasm/src/index.ts", "//", ts)
