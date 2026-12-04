#requires -Version 5.1
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Project,
  [Parameter(Mandatory)][ValidateSet('Win32','Win64')][string]$Platform,
  [Parameter(Mandatory)][string]$Studio,
  [Parameter(Mandatory)][string]$IncludeDirectory,
  [Parameter(Mandatory)][string]$BuildInputs,
  [Parameter(Mandatory)][string]$CompletionScript,
  [Parameter(Mandatory)][string]$PowerShell,
  [string]$Configuration,
  [switch]$DelphiAllocator
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$environment = & $env:ComSpec /d /s /c "call `"$Studio\bin\rsvars.bat`" >nul && set"
if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the Delphi build environment' }
foreach ($line in $environment) {
  if ($line -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($Matches[1],$Matches[2]) }
}
$binaryDirectory = if ($Platform -eq 'Win64') { 'bin64' } else { 'bin' }
$env:PATH = (Join-Path $Studio $binaryDirectory) + ';' + $env:PATH
Add-Type -Path (Join-Path $env:FrameworkDir 'Microsoft.Build.dll')
$collection = New-Object Microsoft.Build.Evaluation.ProjectCollection
try {
  $globals = New-Object 'Collections.Generic.Dictionary[string,string]'
  $globals['Platform'] = $Platform
  if ($Configuration) { $globals['Config'] = $Configuration }
  $evaluated = New-Object Microsoft.Build.Evaluation.Project($Project,$globals,$collection.DefaultToolsVersion,$collection)
  $root = $evaluated.Xml
  $configure = $root.AddTarget('Rust4DelphiInputs')
  $configure.BeforeTargets = '__RemoveLatestBackSlashFromPaths;_PasCoreCompile'
  $properties = $configure.AddPropertyGroup()
  $escapedDirectory = [Microsoft.Build.Evaluation.ProjectCollection]::Escape($IncludeDirectory)
  [void]$properties.AddProperty('IncludePath', $escapedDirectory + ';$(IncludePath)')
  [void]$properties.AddProperty('_ObjectPath', $escapedDirectory + ';$(_ObjectPath)')
  [void]$properties.AddProperty('DCC_MapFile','3')
  if ($DelphiAllocator) { [void]$properties.AddProperty('DCC_Define','$(DCC_Define);DELPHI_RUST_ALLOCATOR') }
  $complete = $root.AddTarget('Rust4DelphiComplete')
  $complete.AfterTargets = '_PasCoreCompile'
  $task = $complete.AddTask('Exec')
  $task.SetParameter('WorkingDirectory','$(MSBuildProjectDirectory)')
  $task.SetParameter('Command', ('"{0}" -NoProfile -File "{1}" -BuildInputs "{2}" -Application "$(FinalOutput)" -ReplaceApplication' -f $PowerShell,$CompletionScript,$BuildInputs))
  $evaluated.ReevaluateIfNecessary()
  $instance = $evaluated.CreateProjectInstance()
  $parameters = New-Object Microsoft.Build.Execution.BuildParameters($collection)
  $logger = New-Object Microsoft.Build.Logging.ConsoleLogger
  $parameters.Loggers = [Microsoft.Build.Framework.ILogger[]]@($logger)
  $request = New-Object Microsoft.Build.Execution.BuildRequestData($instance,[string[]]@('Build'),$null,[Microsoft.Build.Execution.BuildRequestDataFlags]::ProvideProjectStateAfterBuild)
  Push-Location (Split-Path -Parent $Project)
  try { $result = [Microsoft.Build.Execution.BuildManager]::DefaultBuildManager.Build($parameters,$request) }
  finally { Pop-Location }
  if ($result.OverallResult -ne [Microsoft.Build.Execution.BuildResultCode]::Success) { throw 'Delphi project build failed' }
  $state = $result.ProjectStateAfterBuild
  $metadata = @{ Project=$Project }
  foreach ($name in @('Config','Platform','MainSource','FinalOutput','DCC_ExeOutput','DCC_DcuOutput','DCC_UnitSearchPath','DCC_Define','DCC_UsePackage')) {
    $metadata[$name] = $state.GetPropertyValue($name)
  }
  $metadata | ConvertTo-Json | Set-Content -LiteralPath (Join-Path (Split-Path -Parent $BuildInputs) 'delphi-project.json') -Encoding UTF8
} finally {
  $collection.UnloadAllProjects()
  $collection.Dispose()
}
