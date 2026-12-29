# PowerShell 7.4+ uses JSON Schema Draft 2020-12 in Test-Json.
param([Parameter(Mandatory)] [string] $Binary)
$ErrorActionPreference = 'Stop'
$schema = Join-Path $PSScriptRoot '../../../docs/schemas/daxparse-v1.schema.json'
foreach ($command in 'check', 'tokens', 'tree', 'refs') {
    foreach ($format in 'json', 'jsonl') {
        $lines = @(& $Binary $command --format $format --include-source -e 'VAR x = [A] RETURN x + T[Z]' -e '1 2' -e '/*😀*/')
        $expected = if ($command -eq 'check') { 1 } else { 0 }
        if ($LASTEXITCODE -ne $expected -or $lines.Count -ne $(if ($format -eq 'json') { 1 } else { 3 })) {
            throw "Unexpected $command $format result"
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
