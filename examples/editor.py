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
