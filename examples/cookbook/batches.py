import dax_parse as dax
import pyarrow as pa

formulas = pa.array(["[Tax]", None, "SUM(", ""])
reports = dax.validate_arrow(formulas, "Measure")
assert reports.field("valid").to_pylist() == [True, None, False, False]
assert reports[2].as_py()["diagnostics"][0]["code"].startswith("DAXP")
assert reports[3].as_py()["error_count"] > 0
print(reports.to_pylist())

analysis = dax.analyze_arrow(formulas, ["calls"], "Measure")
assert analysis.field("status").to_pylist() == ["valid", "null", "invalid", "empty"]
assert analysis.field("calls").to_pylist() == [0, None, None, None]

# Only rename valid rows: an invalid source would abort the operation.
valid = formulas.filter(reports.field("valid"))
renamed = dax.rename_references_arrow(valid, "Measure", "Tax", "VAT")
assert renamed.to_pylist() == ["[VAT]"]
assert dax.extract_references_arrow(renamed)[0].as_py()[0]["name"] == "VAT"
