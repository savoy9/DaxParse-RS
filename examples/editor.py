from dax_parse import Document, DocumentError

doc = Document("F(1, ")
caret = doc.cursor(5)
print(caret.calls().value)
print(caret.expectations().value)
doc.update("F(1, 2)")
try:
    caret.calls()
except DocumentError as exc:
    assert exc.code == "StaleRevision"
else:
    raise AssertionError("Expected an expired cursor")

doc.update("VAR x=1 RETURN F(x, ")
print(doc.cursor(17).definition().value, doc.cursor(20).visible().value)
doc.update("VAR x=1\r\nF(x)")
print(doc.diagnostics, doc.explain(0), doc.explain(0, group=True))
from dax_parse.editor import Proposal

repair = doc.correction(0)
if isinstance(repair, Proposal):
    print(repair.changes)
    repair.apply(doc)
rename = doc.cursor(4).rename("amount")
if isinstance(rename, Proposal):
    print(rename.changes)
    rename.apply(doc)
