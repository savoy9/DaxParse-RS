from pathlib import Path
from dax_parse import Document, DocumentError
from dax_parse.editor import Proposal
from dax_parse.syntax import Call, Lambda, Parentheses, RowConstructor, TableConstructor, Span
from dax_parse.text import to_index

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
repair = doc.correction(0)
if isinstance(repair, Proposal):
    print(repair.changes)
    repair.apply(doc)
rename = doc.cursor(4).rename("amount")
if isinstance(rename, Proposal):
    print(rename.changes)
    rename.apply(doc)
assert doc.source == "VAR amount=1\r\nRETURN F(amount)"

# Both ranges refer to the same pre-edit buffer.
doc.update("1 /*keep*/ + 2")
doc.apply_edits([(0, 1, "10"), (13, 1, "20")])
assert doc.source == "10 /*keep*/ + 20"


def structure(d, offset):
    pairs, folds, highlights = [], [], []
    source = d.source
    for node in d.root.walk():
        if not isinstance(node, (Call, Lambda, Parentheses, RowConstructor, TableConstructor)):
            continue
        left, right = node.open, node.close
        if left.is_missing or right.is_missing:
            continue
        pairs.append((left.span, right.span))
        start, end = sum(left.span), right.span.start
        text = source[to_index(source, start):to_index(source, end)]
        if "\n" in text or "\r" in text:
            folds.append(Span(start, end-start))
    for t in d.root.tokens():
        for part in (*t.leading_trivia, t, *t.trailing_trivia):
            if part.span.length:
                highlights.append((part.span, part.kind))
    token = d.token_at(offset)
    selection = list(dict.fromkeys(n.span for n in (token, token.parent, *token.parent.ancestors())
                                   if n.span.length))
    return pairs, folds, highlights, selection


fixtures = Path(__file__).parents[1] / "fixtures" / "editor-structure.tsv"
for line in fixtures.read_text(encoding="utf8").splitlines():
    text, pairs, folds = line.split("\t")
    doc.update(text.replace("\\r\\n", "\r\n"))
    matches, regions, colors, selection = structure(doc, 0)
    assert (len(matches), len(regions)) == (int(pairs), int(folds))
    print(matches, regions, colors, selection)
