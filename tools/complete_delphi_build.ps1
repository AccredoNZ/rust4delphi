[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$BuildInputs,
  [Parameter(Mandatory)][string]$Application,
  [switch]$ReplaceApplication
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$inputs = Get-Content -LiteralPath $BuildInputs -Raw | ConvertFrom-Json
foreach ($property in $inputs.PSObject.Properties) { Set-Variable -Name $property.Name -Value $property.Value }
Import-Module (Join-Path $kit 'src\DelphiRustKit.psm1') -Force -DisableNameChecking
$exe = [IO.Path]::GetFullPath($Application)
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Delphi output missing: $exe" }
$map = [IO.Path]::ChangeExtension($exe,'.map')
$linkerMap = [IO.Path]::ChangeExtension($exe,'.linker.map')
$name = [IO.Path]::GetFileNameWithoutExtension($exe)
$anchor = $exe
if ($ReplaceApplication -and $Arch -eq 'win64') {
  $anchor = Join-Path $BuildRoot 'delphi-unmerged.exe'
  Copy-Item -LiteralPath $exe -Destination $anchor -Force
}
Push-Location $BuildRoot
try {
  if ($Arch -eq 'win64') {
    $merged = Join-Path $BuildRoot "$name-linked.exe"
    Invoke-Win64HostGate -WorkingDirectory $BuildRoot -Python $Python -RustTools $rustTools `
      -PanicUnwind:$PanicUnwind -PrepareScript (Join-Path $kit 'tools\python\prepare_rust.py') `
      -OriginalObject $prepared.CombinedObject -InputExe $exe -MergedExe $merged `
      -Map $map -DerivedPdata $prepared.DerivedPdata `
      -RdataCheck (Join-Path $kit 'tools\python\check_distinct_rdata_refs.py') `
      -MetadataCheck (Join-Path $kit 'tools\python\independent_validate.py') `
      -DirectMap $prepared.DirectMap -NativeDeclarations $prepared.NativeDeclarations `
      -Results $results -Commands $commands
    if ($ReplaceApplication) { Copy-Item -LiteralPath $merged -Destination $exe -Force }
    else { $exe = $merged }
  }
  $debugOptions = if ($DebugSymbols) { @{Map2Pdb=$Map2Pdb;Commands=$commands;Results=$results} } else { @{} }
  Publish-DelphiRustSymbols @debugOptions -Map $map -SymbolNames $prepared.SymbolNames -Application $exe
  if ($DebugSymbols -and $Arch -eq 'win64') {
    $metadata = if ($PanicUnwind) { 'validate-unwind' } else { 'validate-metadata' }
    $rdata = if ($PanicUnwind) { 'validate-unwind-rdata' } else { 'validate-rdata' }
    $inputs = @($prepared.CombinedObject,$exe,$linkerMap,$anchor)
    if (-not $PanicUnwind) { $inputs += @($prepared.DirectMap,$prepared.NativeDeclarations) }
    if ($rustTools) {
      Invoke-Zero 'Validate PDB bound exception metadata' $rustTools (@($metadata) + $inputs) $null $commands $results
      Invoke-Zero 'Validate PDB bound rdata references' $rustTools @($rdata,$prepared.CombinedObject,$exe,$linkerMap) $null $commands $results
    } else {
      $metadataScript = if ($PanicUnwind) { 'independent_validate_unwind.py' } else { 'independent_validate.py' }
      $rdataScript = if ($PanicUnwind) { 'check_unwind_rdata_refs.py' } else { 'check_distinct_rdata_refs.py' }
      Invoke-Zero 'Validate PDB bound exception metadata' $Python (@((Join-Path $kit "tools\$metadataScript")) + $inputs) $null $commands $results
      Invoke-Zero 'Validate PDB bound rdata references' $Python @((Join-Path $kit "tools\$rdataScript"),$prepared.CombinedObject,$exe,$linkerMap) $null $commands $results
    }
  }
  @{ Application=$exe; Map=$map } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $results 'application-output.json') -Encoding utf8NoBOM
} finally { Pop-Location }
