[CmdletBinding()]
param(
  [ValidateSet('win32','win64')][string]$Arch = 'win64',
  [ValidateSet('Python','Rust')][string]$Tool = 'Rust',
  [switch]$DebugSymbols,
  [string]$Studio,
  [string]$MsvcTools,
  [string]$Python,
  [string]$Cargo
)
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$options = @{
  Arch = $Arch
  Tool = $Tool
  CrateManifest = Join-Path $PSScriptRoot 'Cargo.toml'
  DelphiProject = Join-Path $PSScriptRoot 'delphi\ZlibDemo.dpr'
  EntrySymbol = 'rustzlib_compress'
  BuildRoot = Join-Path $kit "build\examples\zlib-rs\$Arch"
  Run = $true
}
foreach ($name in @('DebugSymbols','Studio','MsvcTools','Python','Cargo')) {
  if ($PSBoundParameters.ContainsKey($name)) { $options[$name] = $PSBoundParameters[$name] }
}
$previousPrefix = $env:LIBZ_RS_SYS_PREFIX
try {
  $env:LIBZ_RS_SYS_PREFIX = 'rszng_'
  & (Join-Path $kit 'build.ps1') @options
} finally {
  $env:LIBZ_RS_SYS_PREFIX = $previousPrefix
}
