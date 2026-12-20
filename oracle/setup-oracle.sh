#!/bin/sh
set -eu
ref="$(dirname "$0")/../.oracle-ref/dax-parser"
if [ ! -e "$ref" ]; then
    git clone --depth 1 --branch v1.0.1 https://github.com/tenfingerseddy/dax-parser.git "$ref"
fi
test -d "$ref/.git" || { echo 'Invalid oracle checkout' >&2; exit 1; }
head=$(git -C "$ref" rev-parse HEAD)
test "$head" = eba79a49d92e73aa847d5790768c08d4f774bff7 || { echo 'Expected dax-parser v1.0.1' >&2; exit 1; }
changes=$(git -C "$ref" -c core.autocrlf=true status --porcelain)
test -z "$changes" || { echo 'Oracle checkout has modified files' >&2; exit 1; }
echo "dax-parser v1.0.1: $head"
