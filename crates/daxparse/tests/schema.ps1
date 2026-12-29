# PowerShell 7.4+ uses JSON Schema Draft 2020-12 in Test-Json.
param([Parameter(Mandatory)] [string] $Binary)
$ErrorActionPreference = 'Stop'
$schema = Join-Path $PSScriptRoot '../../../docs/schemas/daxparse-v1.schema.json'
$batch = Get-Content -Raw $schema | ConvertFrom-Json -AsHashtable
$batch.Remove('oneOf')
$batch['$ref'] = '#/$defs/batchResult'
$batchSchema = $batch | ConvertTo-Json -Depth 100
foreach ($case in @(
    @{ argv = 'context', '--offset', '5', '-e', 'F(1, '; field = 'context'; exit = 0 }
    @{ argv = 'context', '--at', '1:16', '-e', 'VAR x=1 RETURN x'; field = 'context'; exit = 0 }
    @{ argv = 'explain', '-e', 'VAR x=1 F(x)'; field = 'explanations'; exit = 0 }
    @{ argv = 'fix', '--diagnostic', '0', '-e', 'F(1'; field = 'diagnostic'; exit = 0 }
    @{ argv = 'fix', '--diagnostic', '0', '-e', 'F(-1'; field = 'refusal'; exit = 4 }
    @{ argv = 'rename', '--offset', '4', '--to', 'net', '-e', 'VAR x=1 RETURN x'; field = 'rewritten'; exit = 0 }
    @{ argv = 'rename', '--offset', '0', '--to', 'net', '-e', '[A]'; field = 'refusal'; exit = 4 }
)) {
    $argv = $case.argv
    foreach ($format in 'json', 'jsonl') {
        $line = & $Binary @argv --format $format
        if ($LASTEXITCODE -ne $case.exit -or !(Test-Json -Json $line -SchemaFile $schema)) {
            throw "Unexpected editor result: $argv $format"
        }
        $bad = $line.Replace('"' + $case.field + '":', '"missing":')
        if (Test-Json -Json $bad -SchemaFile $schema -ErrorAction SilentlyContinue) {
            throw "Schema accepted missing $($case.field)"
        }
        if ($case.exit -eq 4 -and (Test-Json -Json ($line.Replace('"rewritten":null', '"rewritten":"bad"')) -SchemaFile $schema -ErrorAction SilentlyContinue)) {
            throw 'Schema accepted a refused rewrite with text'
        }
    }
}
foreach ($command in 'check', 'tokens', 'tree', 'refs', 'analyze', 'fingerprint', 'literals', 'template') {
    $records = @('{"dax":null}', '{"dax":"1 +"}', '{"dax":"1"}') | & $Binary $command --input-format jsonl --include-source
    if ($LASTEXITCODE -ne [int]($command -eq 'check') -or $records.Count -ne 3) {
        throw "Unexpected batch result for $command"
    }
    foreach ($record in $records) {
        if (!(Test-Json -Json $record -Schema $batchSchema)) { throw "Invalid batch $command" }
        if (Test-Json -Json ($record.Replace('"row_index":', '"missing":')) -Schema $batchSchema -ErrorAction SilentlyContinue) {
            throw 'Batch schema accepted a missing row_index'
        }
    }
    foreach ($format in 'json', 'jsonl') {
        $lines = @(& $Binary $command --format $format --include-source -e 'VAR x = [A] RETURN x + T[Z] + 42' -e '1 2' -e '/*😀*/')
        $expected = if ($command -in 'tokens', 'tree', 'refs') { 0 } else { 1 }
        if ($LASTEXITCODE -ne $expected -or $lines.Count -ne $(if ($format -eq 'json') { 1 } else { 3 })) {
            throw "Unexpected $command $format result"
        }
        $selected = & $Binary analyze --format jsonl --select metrics,dependencies,fingerprint,l1_canonical,literals,template -e 'VAR x=1 RETURN ROW("😀", x+2)'
        if ($LASTEXITCODE -ne 0 -or !(Test-Json -Json $selected -SchemaFile $schema)) {
            throw 'Invalid selected analysis'
        }
        foreach ($bad in @(
            ($selected -replace '"l1":"[0-9a-f]+"', '"l1":"NOT_HEX"')
            ($selected -replace '"l1_canonical":"[^"]+"', '"l1_canonical":"!"')
            ($selected.Replace('"placeholders":', '"missing":'))
            ($selected.Replace('"slot":null', '"slot":0'))
            ($selected.Replace('"valid":true', '"valid":false').Replace('"status":"valid"', '"status":"invalid"'))
        )) {
            if (Test-Json -Json $bad -SchemaFile $schema -ErrorAction SilentlyContinue) {
                throw "Schema accepted malformed analysis: $bad"
            }
        }
        foreach ($line in $lines) {
            if (!(Test-Json -Json $line -SchemaFile $schema)) { throw "Invalid $command $format" }
            $bad = $line.Replace('"offsetUnit":"utf16"', '"offsetUnit":"other"')
            if (Test-Json -Json $bad -SchemaFile $schema -ErrorAction SilentlyContinue) {
                throw "Schema failed to reject invalid $command $format coordinates"
            }
        }
    }
}
