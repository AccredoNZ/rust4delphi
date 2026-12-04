[CmdletBinding()]
param(
  [ValidateSet('win32','win64')][string]$Arch = 'win64',
  [ValidateSet('Rust','Python')][string]$Tool = 'Rust',
  [ValidateSet('Release','Debug')][string]$Configuration = 'Release',
  [switch]$DebugSymbols,
  [switch]$DprPath
)
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$fixture = Join-Path $kit 'tests\fixtures\project-settings'
$project = Join-Path $fixture 'delphi\ExistingProject.dproj'
$properties = Join-Path $fixture 'delphi\ProjectSettings.props'
$hashes = @{}
foreach ($path in @($project,$properties)) { $hashes[$path] = (Get-FileHash -LiteralPath $path).Hash }
$options = @{ Arch=$Arch; Tool=$Tool; Configuration=$Configuration; DebugSymbols=$DebugSymbols }
$inputProject = if ($DprPath) { [IO.Path]::ChangeExtension($project,'.dpr') } else { $project }
$generated = Join-Path $kit "build\project-settings\generated\$Arch"
if ($DprPath) { $generated += ' dpr' }
& (Join-Path $kit 'build.ps1') @options -CrateManifest (Join-Path $fixture 'Cargo.toml') -DelphiProject $inputProject -EntrySymbol rust_sum -BuildRoot $generated -Run
$results = Join-Path $generated 'results'
$metadata = Get-Content -LiteralPath (Join-Path $results 'delphi-project.json') -Raw | ConvertFrom-Json
$completed = Get-Content -LiteralPath (Join-Path $results 'application-output.json') -Raw | ConvertFrom-Json
foreach ($path in $hashes.Keys) {
  if ((Get-FileHash -LiteralPath $path).Hash -ne $hashes[$path]) { throw "Project input was modified: $path" }
}
if ($metadata.Config -ne $Configuration -or $metadata.Platform -ine $Arch) { throw 'Requested Delphi configuration/platform was not used' }
if ($metadata.DCC_Define -notmatch 'EXISTING_PROJECT' -or $metadata.DCC_Define -notmatch "PROJECT_$($Configuration.ToUpperInvariant())") { throw 'Existing project defines were lost' }
if ($metadata.DCC_UnitSearchPath -notmatch 'units;include') { throw 'Existing project search paths were lost' }
$expected = [IO.Path]::GetFullPath((Join-Path $kit "build\project-settings\$Arch\$Configuration\bin\ExistingProject.exe"))
if ($completed.Application -ine $expected) { throw 'Existing project executable location/name was changed' }
$postBuild = Get-Content -LiteralPath (Join-Path (Split-Path -Parent $expected) 'post-build.txt') -Raw
if ($postBuild -notmatch "15 \($Configuration\)" -or $postBuild -notmatch 'Project post-build event passed') { throw 'Project post-build event did not run the finished application' }
if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent (Split-Path -Parent $expected)) 'dcu\ProjectOptions.dcu'))) { throw 'Existing project DCU output was not preserved' }
if ($Arch -eq 'win64') {
  $negative = Join-Path $generated 'delphi-unmerged.exe'
  $diagnostic = & $negative --post-build 2>&1 | Out-String
  if ($LASTEXITCODE -ne 1 -or $diagnostic -notmatch 'Rust unwind metadata is not linked') { throw 'Unmerged executable negative control did not fail for missing Rust unwind metadata' }
}
if ($DebugSymbols -and -not (Test-Path -LiteralPath ([IO.Path]::ChangeExtension($expected,'.pdb')))) { throw 'Bound project PDB was not generated' }
Write-Output "PASS: $Arch $Tool $Configuration project settings, unchanged source, original outputs, and post-build application."
