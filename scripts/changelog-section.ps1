# Prints the CHANGELOG.md section for one version, for use as release notes.
#   pwsh scripts/changelog-section.ps1 1.8.0
param([Parameter(Mandatory)][string]$Version)
$lines = Get-Content -Encoding utf8 (Join-Path (Split-Path $PSScriptRoot) 'CHANGELOG.md')
$out = @(); $inside = $false
foreach ($l in $lines) {
    if ($l -match '^## (\S+)') {
        if ($inside) { break }
        $inside = $Matches[1] -eq $Version
        continue
    }
    if ($inside) { $out += $l }
}
if ($out.Count -eq 0) { Write-Error "No CHANGELOG.md section for $Version"; exit 1 }
($out -join "`n").Trim()
