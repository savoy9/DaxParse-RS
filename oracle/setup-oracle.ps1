$ErrorActionPreference = 'Stop'
$ref = Join-Path $PSScriptRoot '..\.oracle-ref\dax-parser'
if (-not (Test-Path -LiteralPath $ref)) {
    git clone --depth 1 --branch v1.0.1 https://github.com/tenfingerseddy/dax-parser.git $ref
    if ($LASTEXITCODE) { throw 'Failed to clone dax-parser v1.0.1' }
}
if (-not (Test-Path -LiteralPath "$ref\.git")) { throw 'Invalid oracle checkout' }
$head = git -C $ref rev-parse HEAD
if ($LASTEXITCODE -or $head -ne 'eba79a49d92e73aa847d5790768c08d4f774bff7') { throw 'Expected dax-parser v1.0.1' }
$changes = git -C $ref -c core.autocrlf=true status --porcelain
if ($LASTEXITCODE -or $changes) { throw 'Oracle checkout has modified files' }
Write-Output "dax-parser v1.0.1: $head"
