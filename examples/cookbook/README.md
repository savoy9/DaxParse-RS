# DAX cookbook: run against v0.3.0

[Choose an API](../../docs/api.md) · [Syntax compatibility](../../docs/compatibility.md) ·
[v0.3.0 release](https://github.com/savoy9/DaxParse-RS/releases/tag/v0.3.0)

Start with a checkout containing this cookbook. Each linked file is a
complete example with assertions, not a fragment to paste into the parser.
Run the commands from the **repository root** in a POSIX shell. The recipes
are independent after setup. The full set uses Linux x86-64 (glibc 2.28+),
edition 2024 Rust, Node 22.12+, Chrome, uv, CPython 3.12 and Java 17 or 21.
You only need the tools for your recipe.

For independent formulas, validate or extract references. To inspect arguments
or edit the same buffer repeatedly, use a [document](../../docs/documents.md).
Use [local analysis](../../docs/analysis.md) for relationships in valid input
and [editor assistance](../../docs/editor.md) for incomplete input.

## Setup

Use GitHub CLI and GNU coreutils to download into a fresh directory and
verify the release. The Rust and npm manifests use these relative paths.
No unpublished workspace build or sample dataset is needed.

```sh
gh release download v0.3.0 --repo savoy9/DaxParse-RS --dir target/cookbook
(cd target/cookbook && sha256sum --check SHA256SUMS)
tar -xzf target/cookbook/dax-core-0.3.0.crate -C target/cookbook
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
The final example uses a typed `Document` to replace a call's fallback
argument without manually locating its span.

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
formats the error from treating a query as a measure, updates a reusable
query document, and checks the function, argument position and target node.
It prints `EVALUATE ROW("Total", /* keep 🌍 */ [VAT])`.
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
on Apple silicon use the `macosx_11_0_arm64` wheel. On Windows x64 use the
`win_amd64` wheel, the environment's `Scripts` directory and `python -X utf8`
for Unicode output. Keep the environment active for the batch recipes.

```sh
uv venv --python 3.12 target/cookbook/.venv
. target/cookbook/.venv/bin/activate
uv pip install --no-index target/cookbook/dax_parse-0.3.0-cp39-abi3-manylinux_2_28_x86_64.whl
python examples/cookbook/scalar.py
python examples/editor.py
```

[Scalar Python](scalar.py) checks both source kinds and prints the edited
formula. It converts both endpoints to Python indices to read the reference, then
passes the **unchanged UTF-16 units** to `apply_edits`. Compare this
single-span edit with `rename_references` when all matching uses should change.
The [editor example](../editor.py) shows a stale cursor, a missing `RETURN`
and a local rename using the same installed wheel.

## Arrow and PySpark: keep nulls separate from errors

```sh
uv pip install pyarrow==20.0.0
python examples/cookbook/batches.py
python examples/analysis.py
```

[Arrow](batches.py) checks `[Tax]`, null, `SUM(` and the empty string.
The validity column is `[True, None, False, False]`. Keep the reports for
diagnostics and filter before renaming; don't turn nulls into empty strings.
`analyze_arrow` distinguishes `valid`, `null`, `invalid` and `empty` in
the same rows. For calls and local dependency edges, see the
[analysis example](../analysis.py).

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

## Format a measure from source

Formatting is **not in v0.3.0**. For prebuilt packages use the
[formatting examples](../../docs/api.md#format-dax) for v0.5.0 or later. To build from this checkout,
skip the release setup above. Run either
example from the repository root with Rust installed. Both compare a one-shot
call with formatting a retained document and check that its source is unchanged.

[Python](format.py), using a fresh environment:

```sh
uv venv --python 3.13 target/format-venv
. target/format-venv/bin/activate
uvx --from maturin==1.12.6 maturin build --manifest-path crates/dax-py/Cargo.toml --release --locked -i python --out target/format-wheels
uv pip install --no-index target/format-wheels/dax_parse-*.whl
python examples/cookbook/format.py
```

[TypeScript](../../packages/dax-wasm/examples/format.ts), using Node 22.12+:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.130' --locked --bin wasm-bindgen
npm ci --prefix packages/dax-wasm
npm run build --prefix packages/dax-wasm
node --experimental-strip-types packages/dax-wasm/examples/format.ts
```

Both print the same text with compact parentheses and the supplied spelling `SUM`:

```dax
VAR x = SUM(T[C])
RETURN
    x + 1
```

See [formatting options and refusal](../../docs/api.md#format-dax).

## Maintaining the examples

[Docs CI](../../.github/workflows/docs.yml) checks Markdown links, runs the
recipes and builds [rustdoc](../../docs/api.md#rust). After setup,
`python docs/generate_signatures.py` refreshes the [declarations](../../docs/signatures.md)
from the npm archive and wheels. Keep [source-build signatures](../../docs/source-signatures.md)
separate: `--source DIR` is for [freshly built packages](../../docs/releases.md#maintainer-procedure).
Update the pinned inputs and lockfiles together when retargeting the cookbook.
