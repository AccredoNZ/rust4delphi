[CmdletBinding()]
param(
  [ValidateSet('win32','win64')][string]$Arch = 'win64',
  [ValidateSet('Rust','Python')][string]$Tool = 'Rust',
  [switch]$DebugSymbols
)
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$buildRoot = Join-Path $kit "build\project-settings-allocator\generated\$Arch"
& (Join-Path $kit 'build.ps1') -Arch $Arch -Tool $Tool -DebugSymbols:$DebugSymbols -CrateManifest (Join-Path $kit 'tests\fixtures\allocator-panic\Cargo.toml') -DelphiProject (Join-Path $PSScriptRoot 'fixtures\allocator-panic\delphi\AllocatorPanic.dproj') -EntrySymbol rust_try_sum -BuildRoot $buildRoot -DelphiAllocator -PanicUnwind -Run
$metadata = Get-Content -LiteralPath (Join-Path $buildRoot 'results\delphi-project.json') -Raw | ConvertFrom-Json
if ($metadata.DCC_Define -notmatch 'EXISTING_ALLOCATOR_PROJECT' -or $metadata.DCC_Define -notmatch 'DELPHI_RUST_ALLOCATOR') { throw 'Allocator integration replaced existing project defines' }
$application = Get-Content -LiteralPath (Join-Path $buildRoot 'results\application.log') -Raw
foreach ($expected in @('Rust allocations through Delphi: 1; freed: 1','Delphi caught: Rust request failed','Rust call after panic: 15')) {
  if (-not $application.Contains($expected)) { throw "Project allocator/panic result missing: $expected" }
}
Write-Output "PASS: $Arch $Tool project allocator, caught panic, recovery, and appended conditional define."
