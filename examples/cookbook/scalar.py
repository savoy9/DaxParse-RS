import dax_parse as dax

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
# For display only: slice two-byte units, not Python code points.
encoded = source.encode("utf-16-le")
assert encoded[2 * start : 2 * (start + length)].decode("utf-16-le") == "[Tax]"
assert start == source.index("[Tax]") + 1
updated = dax.apply_edits(source, [(start, length, dax.quote_bracketed_name("VAT"))])
assert updated == "SUM('Sales'[Amount]) + /* keep 🌍 */ [VAT]"
assert dax.validate(updated, "Measure")["valid"]
assert updated == dax.rename_references(source, "Measure", "Tax", "VAT")
print(updated)
