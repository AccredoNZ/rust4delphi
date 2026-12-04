[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('win32','win64')][string]$Arch,
  [Parameter(Mandatory)][string]$CrateManifest,
  [Parameter(Mandatory)][string]$DelphiProject,
  [Parameter(Mandatory)][string]$EntrySymbol,
  [string]$LibraryName,
  [string]$Configuration,
  [ValidateSet('Python','Rust')][string]$Tool = 'Rust',
  [switch]$DelphiAllocator,
  [switch]$PanicUnwind,
  [switch]$DebugSymbols,
  [switch]$Run,
  [string]$Map2Pdb,
  [string]$BuildRoot,
  [string]$Studio = 'C:\Program Files (x86)\Embarcadero\Studio\37.0',
  [string]$MsvcTools = 'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133',
  [string]$Python = 'C:\Python314\python.exe',
  [string]$Cargo = 'cargo'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$kit = $PSScriptRoot
$manifest = (Resolve-Path -LiteralPath $CrateManifest).Path
$project = (Resolve-Path -LiteralPath $DelphiProject).Path
if ([IO.Path]::GetExtension($project) -ieq '.dpr') {
  $sidecar = [IO.Path]::ChangeExtension($project,'.dproj')
  if (Test-Path -LiteralPath $sidecar -PathType Leaf) { $project = $sidecar }
}
$projectBuild = [IO.Path]::GetExtension($project) -ieq '.dproj'
if (-not $projectBuild -and [IO.Path]::GetExtension($project) -ine '.dpr') { throw 'DelphiProject must be a .dproj or .dpr file' }
if ($Configuration -and -not $projectBuild) { throw 'Configuration requires a Delphi .dproj file' }
$projectDirectory = Split-Path -Parent $project
if (-not $BuildRoot) { $BuildRoot = Join-Path $projectDirectory "build\$Arch" }
$BuildRoot = [IO.Path]::GetFullPath($BuildRoot)
$volume = Get-PSDrive -Name ([IO.Path]::GetPathRoot($BuildRoot).TrimEnd('\',':'))
$reserve = [Math]::Max(50GB,($volume.Free + $volume.Used)/10)
if ($volume.Free - 1GB -lt $reserve) { throw "Insufficient build space: free=$($volume.Free) reserve=$reserve estimate=1073741824" }
$results = Join-Path $BuildRoot 'results'
New-Item -ItemType Directory -Force -Path $results | Out-Null
$commands = Join-Path $results 'commands.log'
Set-Content -LiteralPath $commands -Value ''
Import-Module (Join-Path $kit 'src\DelphiRustKit.psm1') -Force -DisableNameChecking
if ($DebugSymbols) {
  $mapOptions = @{Map2Pdb=$Map2Pdb}
  if (Test-Path -LiteralPath (Join-Path $kit 'rust4delphi.exe') -PathType Leaf) {
    $mapOptions.CacheDirectory = Join-Path $env:LOCALAPPDATA 'rust4delphi\tools\map2pdb'
  }
  $Map2Pdb = Get-DelphiRustMap2Pdb @mapOptions
}

if (-not $LibraryName) {
  $metadataText = & $Cargo +1.97.0 metadata --no-deps --format-version 1 --manifest-path $manifest
  if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed' }
  $metadata = $metadataText | ConvertFrom-Json
  $package = @($metadata.packages | Where-Object { [IO.Path]::GetFullPath($_.manifest_path) -eq $manifest })
  $library = @($package.targets | Where-Object { 'staticlib' -in $_.crate_types })
  if ($library.Count -ne 1) { throw 'Expected one staticlib target in the crate manifest' }
  $LibraryName = $library[0].name
}
$rustTools = ''
if ($Tool -eq 'Rust') {
  $rustTools = Join-Path $kit 'rust4delphi.exe'
  if (-not (Test-Path -LiteralPath $rustTools -PathType Leaf)) {
    $targetDir = Join-Path $kit 'build\tools-target'
    Invoke-Zero 'Build Rust tools' $Cargo @('+1.97.0','build','--locked','--release','--manifest-path',(Join-Path $kit 'Cargo.toml'),'--target-dir',$targetDir) $null $commands $results
    $rustTools = Join-Path $targetDir 'release\rust4delphi.exe'
  }
}
$target = if ($Arch -eq 'win64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$msvcArch = if ($Arch -eq 'win64') { 'x64' } else { 'x86' }
$llvm = Join-Path $Studio 'bin64'
$cargoOutput = Join-Path $BuildRoot 'target'
$variables = @('RUSTC_BOOTSTRAP','RUSTFLAGS','CARGO_PROFILE_RELEASE_PANIC','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_CODEGEN_UNITS','CARGO_PROFILE_RELEASE_OPT_LEVEL','RUST4DELPHI_ROOT')
$saved = @{}
foreach ($name in $variables) { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
  $env:RUSTC_BOOTSTRAP = '1'
  $env:RUSTFLAGS = '-C target-feature=+crt-static -Z tls-model=emulated'
  if ($Arch -eq 'win32') { $env:RUSTFLAGS += ' -C force-frame-pointers=yes' }
  if ($DelphiAllocator) { $env:RUSTFLAGS += ' --cfg delphi_allocator' }
  $env:CARGO_PROFILE_RELEASE_PANIC = if ($PanicUnwind) { 'unwind' } else { 'abort' }
  $env:CARGO_PROFILE_RELEASE_LTO = 'fat'
  $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
  $env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '2'
  $env:RUST4DELPHI_ROOT = $kit.Replace('\','/')
  Invoke-Zero 'Build Rust crate' $Cargo @('+1.97.0','rustc','--crate-type','staticlib','--message-format=json-render-diagnostics','--lib','--release','--manifest-path',$manifest,'--target',$target,'--target-dir',$cargoOutput) $null $commands $results
} finally {
  foreach ($name in $variables) {
    if ($null -eq $saved[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
    else { [Environment]::SetEnvironmentVariable($name,$saved[$name]) }
  }
}
$nativeDirectories = [Collections.Generic.List[string]]::new()
$nativeLibraries = [Collections.Generic.List[string]]::new()
foreach ($line in [IO.File]::ReadLines((Join-Path $results 'build-rust-crate.log'))) {
  if (-not $line.StartsWith('{',[StringComparison]::Ordinal)) { continue }
  $message = $line | ConvertFrom-Json
  if ($message.reason -ne 'build-script-executed') { continue }
  foreach ($path in $message.linked_paths) {
    $nativeDirectories.Add(($path -replace '^(?:native|all|dependency|crate)=',''))
  }
  foreach ($library in $message.linked_libs) {
    if ($library -match '^static(?::[^=]+)?=(?<name>[^:]+)') { $nativeLibraries.Add($Matches.name) }
  }
}
$nativeArchives = foreach ($library in @($nativeLibraries | Select-Object -Unique)) {
  foreach ($directory in $nativeDirectories) {
    $candidates = @("$library.lib","lib$library.a","$library.a") | ForEach-Object { Join-Path $directory $_ } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf }
    if (@($candidates).Count) { [IO.Path]::GetFullPath(@($candidates)[0]); break }
  }
}
Copy-Item -LiteralPath (Join-Path $kit 'src\bindings.inc') -Destination (Join-Path $BuildRoot 'bindings.inc') -Force
Copy-Item -LiteralPath (Join-Path $kit 'src\startup.inc') -Destination (Join-Path $BuildRoot 'startup.inc') -Force
$prepared = Prepare-DelphiRustStaticObject -Arch $Arch -PanicUnwind:$PanicUnwind `
  -NativeArchives @($nativeArchives) -RustArchive (Join-Path $cargoOutput "$target\release\$LibraryName.lib") -EntrySymbol $EntrySymbol `
  -WorkDirectory (Join-Path $BuildRoot 'objects') -OutputObject (Join-Path $BuildRoot 'rust.obj') `
  -UndefinedSymbols (Join-Path $BuildRoot 'undefined.txt') -Bindings (Join-Path $BuildRoot 'bindings.inc') `
  -NativeDeclarations (Join-Path $BuildRoot 'native-imports.inc') `
  -RuntimeTemplate (Join-Path $kit 'src\runtime.inc') -RuntimeInclude (Join-Path $BuildRoot 'runtime.inc') `
  -ArchiveTool (Join-Path $llvm 'llvm-ar.exe') -Nm (Join-Path $llvm 'llvm-nm.exe') `
  -Objcopy (Join-Path $llvm 'llvm-objcopy.exe') -Dumpbin (Join-Path $MsvcTools "bin\Hostx64\$msvcArch\dumpbin.exe") `
  -Python $Python -CoffScript (Join-Path $kit 'tools\python\prepare_rust.py') `
  -ValidateBindingsScript (Join-Path $kit 'tools\python\validate_bindings.py') -RustTools $rustTools `
  -Commands $commands -Results $results
$buildInputs = Join-Path $results 'delphi-build-inputs.json'
@{ kit=$kit; Arch=$Arch; BuildRoot=$BuildRoot; results=$results; commands=$commands;
   prepared=$prepared; Python=$Python; rustTools=$rustTools; PanicUnwind=[bool]$PanicUnwind;
   DebugSymbols=[bool]$DebugSymbols; Map2Pdb=$Map2Pdb } |
  ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $buildInputs -Encoding utf8NoBOM
$completionScript = Join-Path $kit 'tools\complete_delphi_build.ps1'
if ($projectBuild) {
  $arguments = @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $kit 'tools\build_delphi_project.ps1'),
    '-Project',$project,'-Platform',$(if ($Arch -eq 'win64') { 'Win64' } else { 'Win32' }),
    '-Studio',$Studio,'-IncludeDirectory',$BuildRoot,'-BuildInputs',$buildInputs,
    '-CompletionScript',$completionScript,'-PowerShell',(Join-Path $PSHOME 'pwsh.exe'))
  if ($Configuration) { $arguments += @('-Configuration',$Configuration) }
  if ($DelphiAllocator) { $arguments += '-DelphiAllocator' }
  Invoke-Zero 'Build Delphi project settings' (Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe') $arguments $null $commands $results
} else {
  Push-Location $BuildRoot
  try {
    $name = [IO.Path]::GetFileNameWithoutExtension($project)
    $arguments = @('--no-config','-B',"-U$Studio\lib\$Arch\release;$projectDirectory", "-I$BuildRoot", "-O$BuildRoot", "-E$BuildRoot", "-N0$BuildRoot",'-GD')
    if ($DelphiAllocator) { $arguments += '-DDELPHI_RUST_ALLOCATOR' }
    $arguments += $project
    Invoke-Zero 'Link Delphi project' (Join-Path $Studio "bin\dcc$($Arch.Substring(3)).exe") $arguments $null $commands $results
    & $completionScript -BuildInputs $buildInputs -Application (Join-Path $BuildRoot "$name.exe")
  } finally { Pop-Location }
}
$completed = Get-Content -LiteralPath (Join-Path $results 'application-output.json') -Raw | ConvertFrom-Json
$exe = $completed.Application
if ($Run) {
  $savedRunPath = $env:PATH
  Push-Location (Split-Path -Parent $exe)
  try {
    if ($projectBuild) {
      $binaryDirectory = if ($Arch -eq 'win64') { 'bin64' } else { 'bin' }
      $env:PATH = (Join-Path $Studio $binaryDirectory) + ';' + $env:PATH
    }
    $runLog = Join-Path $results 'application.log'
    Invoke-Zero 'Run Delphi application' $exe @() $runLog $commands $results
    Get-Content -LiteralPath $runLog
  } finally {
    $env:PATH = $savedRunPath
    Pop-Location
  }
}
Write-Output $exe
