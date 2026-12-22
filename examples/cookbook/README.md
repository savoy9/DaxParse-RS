# DAX cookbook: run against v0.1.1

[Choose an API](../../docs/api.md) · [Syntax compatibility](../../docs/compatibility.md) ·
[Installation and platforms](../../README.md#install-v011)

Start with a checkout containing this cookbook. Each linked file is a
complete example with assertions, not a fragment to paste into the parser.
Run the commands from the **repository root** in a POSIX shell. The recipes
are independent after setup. The full set uses Linux x86-64 (glibc 2.34+),
edition 2024 Rust, Node 22.12+, Chrome, uv, CPython 3.12 and Java 17 or 21.
You only need the tools for your recipe.

For **unreleased** diagnostic formatting, use the separate
[source-build examples](../../docs/api.md#diagnostic-details-unreleased).
The [Node and browser](../../tools/release/consumer.mjs) and
[Python](../../tools/release/smoke.sh) package checks exercise the missing
`RETURN` example against new builds, not the archives used below.

## Setup

Use GitHub CLI and GNU coreutils to download into a fresh directory and
verify the release. The Rust and npm manifests use these relative paths.
No unpublished workspace build or sample dataset is needed.

```sh
gh release download v0.1.1 --repo savoy9/DaxParse-RS --dir target/cookbook
(cd target/cookbook && sha256sum --check SHA256SUMS)
tar -xzf target/cookbook/dax-core-0.1.1.crate -C target/cookbook
```

## Rust: choose a root, then inspect and edit

[Run the Rust source](src/main.rs) with the packaged crate:

```sh
cargo run --manifest-path examples/cookbook/Cargo.toml --locked
```

`SUM(T[X])` is a measure body, not a query; `EVALUATE T` reverses the
result. `validate_into` needs no tree. `ReducedReferences` then lists a
function, a qualified column and a measure. To inspect the call argument
and replace only `[Tax]`, the example switches to a full parse. It checks
the comment survived and the updated tree renders exactly the new text.

The globe in the comment occupies four UTF-8 bytes but only two UTF-16
units. `span_to_utf16` converts the target span; convert **start and end**
back separately before slicing Rust text. `LineIndex::position` takes a
byte offset and returns a one-based line and UTF-16 column.

## Node and browser

Install the packaged tarball and example tools with Node 22.12+:

```sh
npm ci --prefix examples/cookbook/web
npm run node --prefix examples/cookbook/web
npm run build --prefix examples/cookbook/web
npm run preview --prefix examples/cookbook/web
```

[Node TypeScript](web/node.ts) uses the package's Node ESM loader. It
rejects a query as a measure, updates a reusable query document, checks
the function and target node, and prints `EVALUATE ROW("Total", /* keep 🌍 */ [VAT])`.
JavaScript `slice` already uses UTF-16. Discard old offsets after edits
and free the document in `finally`, not after each read.

Open the preview URL printed by Vite: the [browser module](web/browser.js)
should display **Valid measure**. The `?url` import makes Vite emit the
package's WASM asset. Fetch that URL and initialize with bytes; don't
guess the hashed filename or load the page via `file:`. Stop preview
with Ctrl+C. With Chrome installed, `npm test --prefix examples/cookbook/web`
runs both recipes, including a [headless check](web/smoke.js) of the production bundle.

## Python: names and comment-preserving edits

Use a fresh virtual environment. These commands select the Linux wheel;
on Windows x64 use the `win_amd64` wheel and the environment's `Scripts`
directory instead. Keep the environment active for the batch recipes.

```sh
uv venv --python 3.12 target/cookbook/.venv
. target/cookbook/.venv/bin/activate
uv pip install target/cookbook/dax_parse-0.1.1-cp39-abi3-manylinux_2_34_x86_64.whl
python examples/cookbook/scalar.py
```

[Scalar Python](scalar.py) checks both source kinds and prints the edited
formula. It slices UTF-16LE bytes to show the original reference, then
passes the **unchanged UTF-16 units** to `apply_edits`. Compare this
single-span edit with `rename_references` when all matching uses should change.

## Arrow and PySpark: keep nulls separate from errors

```sh
uv pip install pyarrow==20.0.0
python examples/cookbook/batches.py
```

[Arrow](batches.py) checks `[Tax]`, null, `SUM(` and the empty string.
The validity column is `[True, None, False, False]`. Keep the reports for
diagnostics and filter before renaming; don't turn nulls into empty strings.

For [local Spark](spark.py), install Java 17 or 21 and use the same
interpreter for driver and worker:

```sh
uv pip install pyspark==4.0.1 pandas==2.3.3
PYSPARK_PYTHON="$(command -v python)" python examples/cookbook/spark.py
```

`mapInArrow` receives multiple record batches. The worker submits just the
formula column, preserving IDs. The second row has null validity and error
count; the third is false with errors. Only this tiny demo collects results.
On a cluster install a compatible wheel and dependencies on **each executor**;
don't ship a native extension as a zipped Python source file.

## Maintaining the examples

[Docs CI](../../.github/workflows/docs.yml) checks Markdown links, runs the
recipes and builds [rustdoc](../../docs/api.md#rust). After setup,
`python docs/generate_signatures.py` refreshes the [declarations](../../docs/signatures.md)
from the npm archive and wheels. Update the pinned inputs and lockfiles
together when deliberately retargeting the cookbook.
