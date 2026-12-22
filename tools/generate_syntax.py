"""Generate typed projections from the direct-child inventory, not the grammar."""
from pathlib import Path
import argparse
import re

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--check", action="store_true")
args = parser.parse_args()
fixture = root / "fixtures/documents.tsv"
packaged = root / "crates/dax-core/fixtures/documents.tsv"
if args.check:
    if fixture.read_bytes() != packaged.read_bytes():
        raise SystemExit("Stale document fixtures")
else:
    packaged.write_bytes(fixture.read_bytes())

names = "IdentifierName QuotedName BracketedName QualifiedName DottedName".split()
generic = """
ParenthesizedExpression PrefixUnaryExpression BinaryExpression MembershipExpression
CallExpression LiteralExpression VariationExpression ArgumentList Argument OmittedArgument
VariableExpression VariableDeclaration ReturnClause TableConstructorExpression
RowConstructorExpression LambdaExpression ParameterList Parameter ParameterTypeClause
TypeHint SubtypeHint PassingModeHint DefaultValueClause ExpressionCompilationUnit
UdfBodyCompilationUnit QueryCompilationUnit VisualCalculationCompilationUnit
FormulaDefinitionCompilationUnit EvaluateStatement OrderByClause OrderByItem StartAtClause
DefineSection MeasureDefinition ColumnDefinition TableDefinition QueryVariableDefinition
FunctionDefinition MParameterDefinition EntityDefinition DefinitionAnnotation VisualShapeClause
VisualAxisClause VisualGroupClause VisualTotalClause VisualDensifyClause
SkippedTokens MissingExpression UnknownStatement
""".split()

source = (root / "crates/dax-core/src/kinds.rs").read_text()
enum = source.split("pub enum NodeKind {")[1].split("}")[0]
kinds = dict(re.findall(r"(\w+) = (\d+)", enum))
if sorted(kinds) != sorted(names + generic):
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


py = ["_filters = {NodeView: 0, Name: 1}", "_named = {Name}", "_kinds = {"]
ts = ["interface SyntaxMap {", "    Name: LiveName;"]
for kind, number in kinds.items():
    cls = "Name" if kind in names else "NodeView"
    py.append(f'    {number}: ("{kind}", {cls}),')
    ts.append(f"    {kind}: {'LiveName' if kind in names else 'NodeView'};")
py.append("}")
ts.extend(["}", "const filters = new Map<string, number>([", "    ['Name', 1],"])
ts.extend(f"    ['{kind}', {number}]," for kind, number in kinds.items())
ts.extend(["]);", "const constructors = new Map<string, typeof LiveNode>(["])
ts.extend(f"    ['{kind}', LiveName]," for kind in names)
ts.extend(["]);", "type NamedKind = " + " | ".join(map(repr, ["Name"] + names)) + ";",
           "const namedKinds = new Set<string>(['Name', ...constructors.keys()]);"])
update("crates/dax-py/python/dax_parse/syntax.py", "#", py)
update("packages/dax-wasm/src/index.ts", "//", ts)
