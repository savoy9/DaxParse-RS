#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
assets=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

tar -xzf "$assets"/dax-core-*.crate
asset=$(basename "$assets"/dax-core-*.crate .crate)
crate="daxparse-core-${asset#dax-core-}"
archive=$(basename "$assets"/daxparse-*.tar.gz .tar.gz)
tar -xzf "$assets/$archive.tar.gz"
cli="./$archive/daxparse"
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; fi
"$cli" --help >help.txt
grep -Fx "daxparse ${crate#daxparse-core-}" help.txt
"$cli" check --quiet -e 'SUM(Sales[Amount])'
"$cli" check --quiet -e 'T.INV.2T(VAR.P(T[X]), ROWS COLUMNS, DESC BLANKS FIRST)'
status=0
"$cli" check --quiet -e 'SUM(' || status=$?
if [[ $status != 1 ]]; then echo "Invalid DAX returned $status, expected 1" >&2; exit 1; fi
"$cli" analyze --select calls --json -e 'SUM([x])' >report.json
python -c 'import json; r = json.load(open("report.json")); assert r["schemaVersion"] == 1 and r["results"][0]["calls"] == 1'

cargo test --locked --offline --quiet --manifest-path "$crate/Cargo.toml"
mkdir src
cat >Cargo.toml <<EOF
[package]
name = "consumer"
version = "0.0.0"
edition = "2024"
[dependencies]
daxparse-core = { path = "$crate" }
EOF
cat >src/main.rs <<'EOF'
fn main() {
    let source = "/*\u{1f600}*/ [x]";
    let tree = dax_core::parse(source, Default::default());
    assert!(tree.diagnostics().next().is_none());
    assert_eq!(tree.to_full_string(tree.root().unwrap(), source), source);
    assert_eq!(tree.references(source).next().unwrap().name, "x");
    assert_eq!(dax_core::DiagCode::ALL.len(), 47);
    assert!(dax_core::parse("SUM(", Default::default()).diagnostics().next().is_some());
}
EOF
cargo generate-lockfile --offline
cargo run --locked --offline

echo '{"private":true}' >package.json
npm install --offline --no-audit --no-fund --ignore-scripts "$assets"/daxparse-wasm-*.tgz
cp "$root/tools/release/consumer.mjs" .
node --input-type=module -e "import { check } from './consumer.mjs'; await check();"
node "$root/packages/dax-wasm/test/bundle.mjs"

uv venv --python "$(python -c 'import sys; print(sys.executable)')" .venv
py=.venv/bin/python
if [[ -f .venv/Scripts/python.exe ]]; then py=.venv/Scripts/python.exe; fi
uv pip install --python "$py" --no-index "$assets"/*.whl
"$py" -I - <<'PY'
import dax_parse as dax
source = "/*\U0001f600*/ [x]"
assert dax.validate(source)["valid"] and not dax.validate("SUM(")["valid"]
ref, = dax.extract_references(source)
assert (ref["start"], ref["length"]) == (7, 3)
assert dax.apply_edits(source, [(7, 3, "[y]")]) == "/*\U0001f600*/ [y]"
broken = "VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])"
issues = dax.format_diagnostics(broken, dax.validate(broken)["diagnostics"], include_excerpt=True)
assert any(d["code"] == "DAXP1080" and d["message"] == "RETURN expected after the variable declarations."
           and d["excerpt"] for d in issues)
PY
uv pip install --python "$py" -r "$root/tools/release/requirements.txt"
# Preserve the catalog test's repository-relative lookup outside the checkout.
mkdir -p crates/dax-py fixtures
cp "$crate/fixtures/messages.tsv" fixtures/
cp "$crate/fixtures/documents.tsv" fixtures/
cp "$crate/fixtures/splices.tsv" fixtures/
cp "$root"/fixtures/{analysis,graph,metrics}.tsv fixtures/
cp "$root"/fixtures/editor-*.tsv fixtures/
cp "$root/fixtures/fingerprint-v1.jsonl" fixtures/
cp "$root/fixtures/format.jsonl" fixtures/
cp -r "$root/crates/dax-py/tests" crates/dax-py/
"$py" -I -m pytest -q crates/dax-py/tests
