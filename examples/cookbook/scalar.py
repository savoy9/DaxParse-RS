import dax_parse as dax
from dax_parse.text import to_index, to_utf16

source = "SUM('Sales'[Amount]) + /* keep 🌍 */ [Tax]"
assert dax.validate(source, "Measure")["valid"]
assert not dax.validate(source, "Query")["valid"]
assert dax.validate("EVALUATE 'Sales'", "Query")["valid"]
assert not dax.validate("EVALUATE 'Sales'", "Measure")["valid"]

refs = dax.extract_references(source, "Measure")
assert [(r["kind"], r["qualifier"], r["name"]) for r in refs] == [
    ("Function", None, "SUM"),
    ("Column", "Sales", "Amount"),
    ("Measure", None, "Tax"),
]
tax = refs[-1]
start, length = tax["start"], tax["length"]
# Convert only for display. Edits still take the original UTF-16 span.
assert source[to_index(source, start) : to_index(source, start + length)] == "[Tax]"
assert to_utf16(source, source.index("[Tax]")) == start
assert start == source.index("[Tax]") + 1
updated = dax.apply_edits(source, [(start, length, dax.quote_bracketed_name("VAT"))])
assert updated == "SUM('Sales'[Amount]) + /* keep 🌍 */ [VAT]"
assert dax.validate(updated, "Measure")["valid"]
assert updated == dax.rename_references(source, "Measure", "Tax", "VAT")
print(updated)
