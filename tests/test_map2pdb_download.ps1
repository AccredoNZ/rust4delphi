[CmdletBinding()]
param([string]$Binary)
$ErrorActionPreference = 'Stop'
$kit = Split-Path -Parent $PSScriptRoot
$module = Import-Module (Join-Path $kit 'src\DelphiRustKit.psm1') -Force -PassThru
$binaryPath = if ($Binary) { (Resolve-Path -LiteralPath $Binary).Path } else { Get-DelphiRustMap2Pdb }
$root = [IO.Path]::GetFullPath((Join-Path $kit ('build\download-tests\' + [guid]::NewGuid().ToString('N'))))
New-Item -ItemType Directory -Force -Path $root | Out-Null
function Assert([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Expect-Failure([scriptblock]$Action, [string]$Message) {
  try { & $Action } catch { if ($_.Exception.Message -like $Message) { return }; throw }
  throw 'Expected failure did not occur'
}
try {
  $nextBinary = Join-Path $root 'next-release.exe'
  $bytes = [IO.File]::ReadAllBytes($binaryPath)
  [IO.File]::WriteAllBytes($nextBinary,($bytes + [byte]0))
  & $module {
    param($Binary,$NextBinary)
    $script:Binaries = @($Binary,$NextBinary)
    $script:Hashes = @($script:Binaries | ForEach-Object { (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash.ToLowerInvariant() })
    $script:ReleaseIndex = 0
    $script:MetadataCalls = 0
    $script:DownloadCalls = 0
    $script:Offline = $false
    $script:BadDigest = $false
    $script:BadDownload = $false
    $script:CompetingCache = $false
    function script:Invoke-RestMethod {
      [CmdletBinding()]
      param([string]$Uri,[hashtable]$Headers,[int]$TimeoutSec)
      if ($Uri -ne 'https://api.github.com/repos/AccredoNZ/map2pdb/releases/latest') { throw 'Unexpected release endpoint' }
      $script:MetadataCalls++
      if ($script:Offline) { throw 'simulated network outage' }
      $digest = if ($script:BadDigest) { 'invalid' } else { 'sha256:' + $script:Hashes[$script:ReleaseIndex] }
      [pscustomobject]@{tag_name="test-$script:ReleaseIndex";assets=@([pscustomobject]@{name='map2pdb-win64.exe';digest=$digest;browser_download_url="https://example.invalid/$script:ReleaseIndex"})}
    }
    function script:Invoke-WebRequest {
      [CmdletBinding()]
      param([string]$Uri,[string]$OutFile)
      $script:DownloadCalls++
      if ($script:Offline) { throw 'simulated network outage' }
      if ($script:BadDownload) { [IO.File]::WriteAllText($OutFile,'corrupt download') }
      else { Copy-Item -LiteralPath $script:Binaries[$script:ReleaseIndex] -Destination $OutFile }
      if ($script:CompetingCache) { Copy-Item -LiteralPath $script:Binaries[$script:ReleaseIndex] -Destination (Join-Path (Split-Path -Parent $OutFile) 'map2pdb.exe') }
    }
  } $binaryPath $nextBinary
  $cache = Join-Path $root 'cache with spaces'
  $exe = Get-DelphiRustMap2Pdb -CacheDirectory $cache
  Assert ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $binaryPath -Algorithm SHA256).Hash) 'Downloaded hash differs'
  Assert ((& $module { $script:DownloadCalls }) -eq 1) 'Clean cache did not download once'
  Assert ((Get-DelphiRustMap2Pdb -CacheDirectory $cache) -eq $exe) 'Valid cache was not reused'
  Assert ((& $module { $script:MetadataCalls }) -eq 2) 'Cached build did not check the latest release'
  Assert ((& $module { $script:DownloadCalls }) -eq 1) 'Valid cache downloaded the same binary again'
  & $module { $script:ReleaseIndex = 1 }
  $upgraded = Get-DelphiRustMap2Pdb -CacheDirectory $cache
  Assert ($upgraded -ne $exe) 'New release was not adopted automatically'
  Assert ((Get-FileHash -LiteralPath $upgraded -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $nextBinary -Algorithm SHA256).Hash) 'New release hash differs'
  Assert ((& $module { $script:DownloadCalls }) -eq 2) 'New release did not download'
  & $module { $script:Offline = $true }
  Assert ((Get-DelphiRustMap2Pdb -CacheDirectory $cache) -eq $upgraded) 'Offline fallback did not use the latest verified copy'
  [IO.File]::WriteAllText($upgraded,'tampered cache')
  Expect-Failure { Get-DelphiRustMap2Pdb -CacheDirectory $cache } '*no verified cached copy*'
  & $module { $script:Offline = $false }
  Assert ((Get-DelphiRustMap2Pdb -CacheDirectory $cache) -eq $upgraded) 'Corrupt cache was not repaired'
  Assert ((Get-FileHash -LiteralPath $upgraded -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $nextBinary -Algorithm SHA256).Hash) 'Repaired hash differs'
  & $module { $script:BadDownload = $true }
  $badCache = Join-Path $root 'bad download'
  Expect-Failure { Get-DelphiRustMap2Pdb -CacheDirectory $badCache } '*SHA-256 mismatch*'
  Assert (@(Get-ChildItem -LiteralPath $badCache -Recurse -File).Count -eq 0) 'Rejected download left executable, metadata or temporary files'
  & $module { $script:BadDownload = $false; $script:BadDigest = $true }
  Expect-Failure { Get-DelphiRustMap2Pdb -CacheDirectory $cache } '*no SHA-256 digest*'
  & $module { $script:BadDigest = $false; $script:Offline = $true }
  Expect-Failure { Get-DelphiRustMap2Pdb -CacheDirectory (Join-Path $root 'offline') } '*no verified cached copy*'
  & $module { $script:Offline = $false; $script:CompetingCache = $true }
  $competingCache = Join-Path $root 'competing installer'
  $competing = Get-DelphiRustMap2Pdb -CacheDirectory $competingCache
  Assert ((Get-FileHash -LiteralPath $competing -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $nextBinary -Algorithm SHA256).Hash) 'Competing cache differs'
  Assert (@(Get-ChildItem -LiteralPath $competingCache -Recurse -Filter '*.download').Count -eq 0) 'Temporary download remains'
  $calls = & $module { @($script:MetadataCalls,$script:DownloadCalls) }
  Assert ((Get-DelphiRustMap2Pdb -Map2Pdb $binaryPath) -eq $binaryPath) 'Explicit override was not used'
  Assert ((& $module { $script:MetadataCalls }) -eq $calls[0]) 'Override checked release metadata'
  Assert ((& $module { $script:DownloadCalls }) -eq $calls[1]) 'Override downloaded a binary'
  Write-Output 'PASS: latest discovery, automatic upgrade, cached reuse, verified offline fallback, tamper recovery, corrupt-download and missing-digest rejection, competing install, override'
} finally {
  Remove-Module $module
  $resolved = (Resolve-Path -LiteralPath $root).Path
  $base = [IO.Path]::GetFullPath((Join-Path $kit 'build\download-tests')) + '\'
  if (-not $resolved.StartsWith($base,[StringComparison]::OrdinalIgnoreCase)) { throw 'Unexpected test cleanup path' }
  Remove-Item -LiteralPath $resolved -Recurse -Force
}
