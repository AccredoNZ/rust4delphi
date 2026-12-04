[CmdletBinding()]
param(
  [ValidateSet('win32','win64')][string]$Arch = 'win64',
  [ValidateSet('Rust','Python')][string]$Tool = 'Rust'
)
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
foreach ($example in @('shared-allocator','panic-unwind')) {
  & (Join-Path $kit "examples\$example\build.ps1") -Arch $Arch -Tool $Tool
  $root = Join-Path $kit "build\examples\$example\$Arch"
  $inputs = Get-Content -LiteralPath (Join-Path $root 'results\delphi-build-inputs.json') -Raw | ConvertFrom-Json
  $commands = Get-Content -LiteralPath (Join-Path $root 'results\commands.log') -Raw
  $application = Get-Content -LiteralPath (Join-Path $root 'results\application.log') -Raw
  if ($example -eq 'shared-allocator') {
    if ($inputs.PanicUnwind) { throw 'Shared allocator example unexpectedly enables panic unwinding' }
    if (-not $commands.Contains('-DDELPHI_RUST_ALLOCATOR')) { throw 'Shared allocator example did not enable the allocator' }
    if ($application -notmatch 'Rust sum: 15' -or $application -notmatch 'Rust allocations through Delphi: 1; freed: 1') { throw 'Shared allocator example result missing' }
  } else {
    if (-not $inputs.PanicUnwind) { throw 'Caught-panic example did not enable unwinding' }
    if ($commands.Contains('-DDELPHI_RUST_ALLOCATOR')) { throw 'Caught-panic example unexpectedly enables the shared allocator' }
    foreach ($expected in @('Rust sum: 15','Delphi caught: Rust request failed','Rust call after panic: 15')) {
      if (-not $application.Contains($expected)) { throw "Caught-panic example result missing: $expected" }
    }
  }
}
Write-Output "PASS: $Arch $Tool allocator and panic examples work independently."
