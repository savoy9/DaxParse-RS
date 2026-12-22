# Working with a document (unreleased)

Use `dax_core::Document::parse`, `dax_parse.Document` or `new DaxDocument` for
repeated reads. Keep [one-shot and column operations](api.md) for independent
inputs. A document owns one lossless parse. `snapshot()` forks an independent
owner at revision zero; `update` advances once even for identical text.
Detached diagnostic records survive updates. Format them against the original
source. Warnings pass strict construction; errors reject it with diagnostics
(`DocumentError::SyntaxRejected` or `SyntaxError.diagnostics`). Updates recover.

```python
from dax_parse import Document
doc = Document("EVALUATE {1}", source_kind="Query", strict=True)
before = doc.snapshot()
doc.update("EVALUATE")
assert before.is_valid and not doc.is_valid
```

```ts
import { init, DaxDocument } from "@daxparse/wasm";
await init();
const doc = new DaxDocument("1", { strict: true });
const before = doc.snapshot();
try {
    doc.update("1 +");
    console.log(before.source, doc.diagnostics());
} finally { before.free(); doc.free(); }
```

Rust takes an owned `String` and `ParseOptions`; opt into strict validation
with `.into_strict()?`. See the executable `Document` rustdoc example.
The [13 entry kinds](compatibility.md#source-kinds) are unchanged. Effective
options are fixed: expression, leading equals off, depth 256 (allowed 0–256).
Use `allow_leading_equals` and `max_depth` in Rust/Python or `allowLeadingEquals`
and `maxDepth` in TypeScript. Existing TS `render()` remains usable; prefer
`source`. No low-level Rust, scalar or Arrow migration is required.
