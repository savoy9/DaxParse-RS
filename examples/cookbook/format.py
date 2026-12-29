"""Use a wheel built from this checkout, not the pinned release."""
import dax_parse as dax

source = "var x=sum(T[C]) return x+1"
doc = dax.Document(source, source_kind="Measure")
style = dict(known_functions=["SUM"], compact_parentheses=True)
result = doc.format(**style)
assert result == dax.format(source, "Measure", **style) == "VAR x = SUM(T[C])\nRETURN\n    x + 1"
assert doc.source == source
print(result)
