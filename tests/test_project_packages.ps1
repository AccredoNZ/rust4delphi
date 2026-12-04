[CmdletBinding()]
param([ValidateSet('win32','win64')][string]$Arch = 'win64')
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$fixture = Join-Path $kit 'tests\fixtures\project-settings'
$root = Join-Path $kit "build\project-settings-packages\$Arch"
$source = Join-Path $root 'source'
foreach ($name in @('ExistingProject.dpr','ExistingProject.dproj','ProjectSettings.props','units\ProjectOptions.pas','include\project-options.inc')) {
  $destination = Join-Path $source $name
  New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
  Copy-Item -LiteralPath (Join-Path $fixture "delphi\$name") -Destination $destination -Force
}
$project = Join-Path $source 'ExistingProject.dproj'
[xml]$xml = Get-Content -LiteralPath $project -Raw
$namespaces = New-Object Xml.XmlNamespaceManager($xml.NameTable)
$namespaces.AddNamespace('m',$xml.DocumentElement.NamespaceURI)
$xml.SelectSingleNode('//m:DCC_ExeOutput',$namespaces).InnerText = '..\bin'
$xml.SelectSingleNode('//m:DCC_DcuOutput',$namespaces).InnerText = '..\dcu'
$package = $xml.CreateElement('DCC_UsePackage',$xml.DocumentElement.NamespaceURI)
$package.InnerText = 'rtl'
[void]$xml.SelectSingleNode('//m:PropertyGroup',$namespaces).AppendChild($package)
$enabled = $xml.CreateElement('DCC_EnabledPackages',$xml.DocumentElement.NamespaceURI)
$enabled.InnerText = 'true'
[void]$xml.SelectSingleNode('//m:PropertyGroup',$namespaces).AppendChild($enabled)
$xml.Save($project)
$pathBefore = $env:PATH
& (Join-Path $kit 'build.ps1') -Arch $Arch -CrateManifest (Join-Path $fixture 'Cargo.toml') -DelphiProject $project -EntrySymbol rust_sum -BuildRoot (Join-Path $root 'generated') -Run
if ($env:PATH -cne $pathBefore) { throw 'Project run leaked changes to the calling process PATH' }
$metadata = Get-Content -LiteralPath (Join-Path $root 'generated\results\delphi-project.json') -Raw | ConvertFrom-Json
if ($metadata.DCC_UsePackage -ne 'rtl') { throw 'Runtime-package setting was not preserved' }
$compilerLog = Get-Content -LiteralPath (Join-Path $root 'generated\results\build-delphi-project-settings.log') -Raw
if (-not $compilerLog.Contains('-LUrtl')) { throw 'The compiler did not receive the existing runtime package' }
$application = Get-Content -LiteralPath (Join-Path $root 'generated\results\application.log') -Raw
if ($application -notmatch 'settings preserved: 15') { throw 'Runtime-package application did not run' }
$postBuild = Get-Content -LiteralPath (Join-Path $root 'bin\post-build.txt') -Raw
if ($postBuild -notmatch 'Project post-build event passed') { throw 'Runtime-package post-build application did not run' }
Write-Output "PASS: $Arch existing runtime package, post-build event, application run, and calling PATH preserved."
