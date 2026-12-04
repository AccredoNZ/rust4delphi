Set-StrictMode -Version Latest

function Get-DelphiRustMap2Pdb {
  param(
    [string]$Map2Pdb,
    [string]$CacheDirectory = (Join-Path $PSScriptRoot '..\build\tools\map2pdb')
  )
  if ($Map2Pdb) { return (Get-Command $Map2Pdb -CommandType Application -ErrorAction Stop).Source }
  $CacheDirectory = [IO.Path]::GetFullPath($CacheDirectory)
  $metadata = Join-Path $CacheDirectory 'latest-verified.json'
  try {
    $latest = Invoke-RestMethod -Uri 'https://api.github.com/repos/AccredoNZ/map2pdb/releases/latest' -Headers @{'User-Agent'='rust4delphi'} -TimeoutSec 15 -ErrorAction Stop
  } catch {
    if (Test-Path -LiteralPath $metadata -PathType Leaf) {
      $cached = Get-Content -LiteralPath $metadata -Raw | ConvertFrom-Json
      if ($cached.sha256 -match '^[0-9a-f]{64}$') {
        $exe = Join-Path $CacheDirectory "$($cached.sha256)\map2pdb.exe"
        if ((Test-Path -LiteralPath $exe -PathType Leaf) -and (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq $cached.sha256) {
          Write-Host "Cannot check the latest map2pdb release; using verified cached $($cached.version)"
          return $exe
        }
      }
    }
    throw 'Cannot check the latest map2pdb release and no verified cached copy is available'
  }
  $assets = @($latest.assets | Where-Object name -eq 'map2pdb-win64.exe')
  if ($assets.Count -ne 1) { throw 'Latest map2pdb release has no unique Windows x64 executable' }
  if ($assets[0].digest -notmatch '^sha256:([0-9a-f]{64})$') { throw 'Latest map2pdb executable has no SHA-256 digest' }
  $release = [pscustomobject]@{version=$latest.tag_name;url=$assets[0].browser_download_url;sha256=$Matches[1].ToLowerInvariant()}
  $directory = Join-Path $CacheDirectory $release.sha256
  $exe = Join-Path $directory 'map2pdb.exe'
  New-Item -ItemType Directory -Force -Path $directory | Out-Null
  if (-not ((Test-Path -LiteralPath $exe -PathType Leaf) -and (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq $release.sha256)) {
    $download = Join-Path $directory ([guid]::NewGuid().ToString('N') + '.download')
    try {
      Write-Host "Downloading map2pdb $($release.version)"
      Invoke-WebRequest -Uri $release.url -OutFile $download -ErrorAction Stop
      if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $release.sha256) { throw "map2pdb SHA-256 mismatch for $($release.version)" }
      if (-not ((Test-Path -LiteralPath $exe -PathType Leaf) -and (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq $release.sha256)) {
        try { [IO.File]::Move($download,$exe,$true) }
        catch {
          if (-not ((Test-Path -LiteralPath $exe -PathType Leaf) -and (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq $release.sha256)) { throw }
        }
      }
    } finally {
      if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download -Force }
    }
  }
  $temporaryMetadata = Join-Path $CacheDirectory ([guid]::NewGuid().ToString('N') + '.json')
  try {
    $release | ConvertTo-Json | Set-Content -LiteralPath $temporaryMetadata -Encoding utf8NoBOM
    [IO.File]::Move($temporaryMetadata,$metadata,$true)
  } finally {
    if (Test-Path -LiteralPath $temporaryMetadata) { Remove-Item -LiteralPath $temporaryMetadata -Force }
  }
  return $exe
}

function Invoke-Zero {
  param(
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Exe,
    [string[]]$Arguments = @(),
    [string]$Log,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  if (-not $Log) {
    $slug = ($Name -replace '[^A-Za-z0-9]+','-').Trim('-').ToLowerInvariant()
    $Log = Join-Path $Results "$slug.log"
  }
  Add-Content $Commands ("COMMAND {0}: exe={1} args={2}" -f $Name, ($Exe | ConvertTo-Json -Compress), (@($Arguments) | ConvertTo-Json -Compress))
  if ([IO.Path]::IsPathRooted($Exe) -and -not (Test-Path -LiteralPath $Exe -PathType Leaf)) { throw "$Name executable missing: $Exe" }
  $saved = $ErrorActionPreference
  $global:LASTEXITCODE = $null
  try {
    $ErrorActionPreference = 'Continue'
    & $Exe @Arguments *> $Log
    $code = $LASTEXITCODE
  } finally {
    $ErrorActionPreference = $saved
  }
  Add-Content $Commands ("EXIT {0}: {1}" -f $Name, $(if ($null -eq $code) {'<none>'} else {$code}))
  if (($null -eq $code) -or ($code -ne 0)) { throw "$Name failed with exit $code; see $Log" }
}

function Test-AllocatorSource {
  param(
    [Parameter(Mandatory)][string]$SourceDir,
    [Parameter(Mandatory)][string]$HostFile
  )
  $stack = Join-Path $SourceDir 'stack.rs'
  $runtime = Join-Path $SourceDir 'runtime.inc'
  if (-not (Select-String -LiteralPath $stack -SimpleMatch '#[global_allocator]' -Quiet)) {
    throw 'Delphi allocator variant is missing Rust #[global_allocator]'
  }
  if (Select-String -LiteralPath $runtime -Pattern 'RustAllocLock|LockRustAlloc|UnlockRustAlloc' -Quiet) {
    throw 'Delphi allocator variant must use FastMM synchronization, not a private allocator lock'
  }
  if (Select-String -LiteralPath $runtime -Pattern '\bGetMem\(' -Quiet) {
    throw 'Delphi allocator must call GetMemory, which returns nil, not GetMem, which raises'
  }
  if (-not (Select-String -LiteralPath $HostFile -SimpleMatch 'System.IsMultiThread := True' -Quiet)) {
    throw "Host initialization must set System.IsMultiThread: $HostFile"
  }
  if (@(Select-String -LiteralPath $runtime -SimpleMatch 'System.IsMultiThread := True' -AllMatches).Count -lt 4) {
    throw 'Every Delphi allocator export must set System.IsMultiThread'
  }
}

function Test-AllocatorCounts {
  param([Parameter(Mandatory)][string]$Text, [Parameter(Mandatory)][string]$Name)
  $allocatorMatch = [regex]::Match($Text, 'Rust global allocator via Delphi: allocs=(\d+) deallocs=(\d+) reallocs=(\d+)')
  if (-not $allocatorMatch.Success) { throw "$Name evidence missing Delphi-backed Rust allocator counts" }
  $allocs = [long]$allocatorMatch.Groups[1].Value
  $deallocs = [long]$allocatorMatch.Groups[2].Value
  $reallocs = [long]$allocatorMatch.Groups[3].Value
  if (-not [regex]::IsMatch($Text, '(?m)^Rust allocator failure: nil, ceiling: nil\r?$')) { throw "$Name evidence missing allocator failure line" }
  if (($allocs -le 0) -or ($allocs -ne $deallocs) -or ($reallocs -le 0)) {
    throw "Invalid Delphi-backed allocator counts: allocs=$allocs deallocs=$deallocs reallocs=$reallocs"
  }
}

function Write-SourceHashes {
  param(
    [Parameter(Mandatory)][string]$SourceDir,
    [Parameter(Mandatory)][string]$Results,
    [Parameter(Mandatory)][string[]]$Files
  )
  Get-FileHash ($Files | ForEach-Object { Join-Path $SourceDir $_ }) -Algorithm SHA256 |
    Select-Object Path,Hash | Format-Table -AutoSize | Out-String -Width 4096 |
    Set-Content (Join-Path $Results 'source-hashes.txt')
}

function Write-Bindings {
  param(
    [Parameter(Mandatory)][string]$Undefined,
    [Parameter(Mandatory)][string]$Destination
  )
  $imports = @(Get-Content $Undefined | ForEach-Object { ($_ -split '\s+')[-1] } | Where-Object { $_.StartsWith('__imp_') })
  $lines = @('var') + @($imports | ForEach-Object { "  ${_}: Pointer;" }) + @('procedure BindImports;', 'var', '  Module: HMODULE;', 'begin')
  foreach ($symbol in $imports) {
    $api = $symbol.Substring(6)
    if ($api -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') { throw "Unexpected import spelling: $api" }
    $dll = 'kernel32.dll'
    if ($api.StartsWith('Nt') -or $api.StartsWith('Rtl')) { $dll = 'ntdll.dll' }
    if ($api -in @('WaitOnAddress','WakeByAddressAll','WakeByAddressSingle')) { $dll = 'kernelbase.dll' }
    $lines += "  Module := GetModuleHandle('$dll');"
    $lines += "  $symbol := GetProcAddress(Module, '$api');"
    $lines += "  if $symbol = nil then begin Writeln('Missing import: $dll!$api'); Flush(Output); ExitProcess(70); end;"
  }
  $lines += 'end;'
  $lines | Set-Content -Encoding utf8 $Destination
}

function Check-Dependencies {
  param(
    [Parameter(Mandatory)][string]$Log,
    [switch]$AllowAdvapi32,
    [string[]]$Extra = @()
  )
  $names = @(Get-Content $Log | ForEach-Object { if ($_ -match '^\s+([A-Za-z0-9_.-]+\.(?:dll|bpl))\s*$') { $Matches[1].ToLowerInvariant() } } | Sort-Object -Unique)
  $allowed = @('kernel32.dll','oleaut32.dll','msvcrt.dll','ntdll.dll','user32.dll')
  if ($AllowAdvapi32) { $allowed += 'advapi32.dll' }
  $allowed += @($Extra | ForEach-Object { $_.ToLowerInvariant() })
  if (($names.Count -eq 0) -or ('kernel32.dll' -notin $names)) { throw 'Dependency output did not contain the expected kernel32.dll import' }
  $unexpected = @($names | Where-Object { $_ -notin $allowed })
  if ($unexpected.Count) { throw "Unexpected dependency: $($unexpected -join ', ')" }
}

function Get-RustCodegenObject {
  param(
    [Parameter(Mandatory)][string]$ArchiveTool,
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$MemberPattern,
    [Parameter(Mandatory)][string]$OriginalObject,
    [Parameter(Mandatory)][string]$ListLog,
    [Parameter(Mandatory)][string]$ExtractLog,
    [Parameter(Mandatory)][string]$ListName,
    [Parameter(Mandatory)][string]$ExtractName,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  Invoke-Zero $ListName $ArchiveTool @('t',$Archive) $ListLog $Commands $Results
  $members = @(Get-Content $ListLog | Where-Object { $_ -match $MemberPattern })
  if ($members.Count -ne 1) { throw "Expected exactly one freshly built Rust codegen object" }
  Invoke-Zero $ExtractName $ArchiveTool @('x',$Archive,$members[0]) $ExtractLog $Commands $Results
  Move-Item -LiteralPath $members[0] -Destination $OriginalObject
  $members[0]
}

function Find-ArchiveMember {
  param(
    [Parameter(Mandatory)][string]$ArchiveTool,
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$Pattern
  )
  if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) { throw "Archive missing: $Archive" }
  $members = & $ArchiveTool t $Archive 2>&1
  if ($LASTEXITCODE -ne 0) { throw "Could not list archive members: $Archive" }
  $matches = @($members | Where-Object { $_.ToString() -match $Pattern })
  if ($matches.Count -ne 1) { throw "Expected one archive member matching '$Pattern' in $Archive; found $($matches.Count)." }
  $matches[0].ToString()
}

function Find-ArchiveMemberBySymbol {
  param(
    [Parameter(Mandatory)][string]$Nm,
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$Symbol,
    [Parameter(Mandatory)][ValidateSet('T','W','D','B','R')][string]$SymbolType,
    [ValidateSet('Win32','Win64')][string]$Arch = 'Win64'
  )
  if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) { throw "Archive missing: $Archive" }
  $output = & $Nm --no-demangle --defined-only -A $Archive 2>&1
  if ($LASTEXITCODE -ne 0) { throw "llvm-nm failed inspecting archive: $Archive" }
  $candidateSymbols = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  [void]$candidateSymbols.Add($Symbol)
  if ($Arch -eq 'Win32' -and -not $Symbol.StartsWith('_',[StringComparison]::Ordinal)) { [void]$candidateSymbols.Add('_' + $Symbol) }
  $members = @($output | ForEach-Object {
    $line = $_.ToString()
    foreach ($candidate in $candidateSymbols) {
      $memberPattern = '\.lib:(?<member>[^:]+):\s+[0-9A-Fa-f]+\s+' + [regex]::Escape($SymbolType) + '\s+' + [regex]::Escape($candidate) + '$'
      if ($line -match $memberPattern) { $Matches['member'] }
    }
  } | Sort-Object -Unique)
  if ($members.Count -ne 1) { throw "Expected one archive member defining $Symbol ($SymbolType) in $Archive; found $($members.Count)." }
  $members[0]
}

function Extract-ArchiveMember {
  param(
    [Parameter(Mandatory)][string]$ArchiveTool,
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$Member,
    [Parameter(Mandatory)][string]$DestinationDirectory,
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) { throw "Archive missing: $Archive" }
  New-Item -ItemType Directory -Force -Path $DestinationDirectory | Out-Null
  $outputPath = Join-Path $DestinationDirectory ([IO.Path]::GetFileName($Member))
  if (Test-Path -LiteralPath $outputPath -PathType Leaf) { Remove-Item -LiteralPath $outputPath -Force }
  Push-Location -LiteralPath $DestinationDirectory
  try { Invoke-Zero $Name $ArchiveTool @('x',$Archive,$Member) $null $Commands $Results }
  finally { Pop-Location }
  if (-not (Test-Path -LiteralPath $outputPath -PathType Leaf) -or (Get-Item -LiteralPath $outputPath).Length -eq 0) {
    throw "Archive member was not extracted: $outputPath"
  }
  $outputPath
}

function Resolve-RustArchiveMembers {
  param(
    [string]$ArchiveTool, [string]$Nm, [string]$Archive,
    [string[]]$Objects, [string]$DestinationDirectory, [string[]]$AdditionalArchives = @(),
    [string]$Commands, [string]$Results
  )
  $members = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
  $providers = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
  foreach ($archivePath in (@($Archive) + $AdditionalArchives | Select-Object -Unique)) {
    $rows = & $Nm --no-demangle -g -A $archivePath 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not index Rust archive: $archivePath" }
    $prefix = [regex]::Escape($archivePath) + ':(?<member>.+?):\s+(?:[0-9a-fA-F]+\s+)?(?<type>[A-Za-z?])\s+(?<symbol>\S+)$'
    foreach ($row in $rows) {
      if ($row.ToString() -notmatch $prefix) { continue }
      $member = $Matches.member; $type = $Matches.type; $symbol = $Matches.symbol
      # Short import members are resolved from DLL exports, not combined as COFF.
      if ($member -match '(?i)\.dll$') { continue }
      $key = $archivePath + '|' + $member
      if (-not $members.ContainsKey($key)) {
        $members[$key] = @{ Archive=$archivePath; Member=$member; Import=$false; Defined = [Collections.Generic.List[string]]::new(); Undefined = [Collections.Generic.List[string]]::new() }
      }
      if ($type -ceq 'I') { $members[$key].Import = $true }
      elseif ($type -ceq 'U') { $members[$key].Undefined.Add($symbol) }
      elseif ($type -cmatch '^[TDRBSCGWVA]$') {
        $members[$key].Defined.Add($symbol)
        if (-not $providers.ContainsKey($symbol)) { $providers[$symbol] = $key }
      }
    }
  }
  $defined = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $needed = [Collections.Generic.Queue[string]]::new()
  $selected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($object in $Objects) {
    $rows = & $Nm --no-demangle -g $object 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not inspect archive input: $object" }
    foreach ($row in $rows) {
      if ($row.ToString() -match '^\s*(?:[0-9a-fA-F]+\s+)?(?<type>[A-Za-z?])\s+(?<symbol>\S+)$') {
        $type = $Matches.type; $symbol = $Matches.symbol
        if ($type -ceq 'U') { $needed.Enqueue($symbol) }
        elseif ($type -cmatch '^[TDRBSCGWVA]$') { [void]$defined.Add($symbol) }
      }
    }
  }
  # These definitions come from Delphi's runtime include rather than the CRT.
  foreach ($symbol in @('memcpy','memcmp','memmove','memset','strlen','__chkstk','_chkstk','__aulldiv','__aullrem','__emutls_get_address','_fltused','__fltused','DelphiRustAlloc','DelphiRustAllocZeroed','DelphiRustDealloc','DelphiRustRealloc','__CxxFrameHandler3')) {
    [void]$defined.Add($symbol); [void]$defined.Add('_' + $symbol)
  }
  $added = [Collections.Generic.List[string]]::new()
  $report = [Collections.Generic.List[object]]::new()
  while ($needed.Count) {
    $symbol = $needed.Dequeue()
    if ($defined.Contains($symbol) -or -not $providers.ContainsKey($symbol)) { continue }
    $key = $providers[$symbol]
    $entry = $members[$key]
    $member = $entry.Member
    if ($entry.Import) { continue }
    if (-not $selected.Add($key)) { continue }
    $directory = Join-Path $DestinationDirectory ('member-{0:D4}' -f $selected.Count)
    $object = Extract-ArchiveMember -ArchiveTool $ArchiveTool -Archive $entry.Archive -Member $member -DestinationDirectory $directory -Name "Resolve archive member for $symbol" -Commands $Commands -Results $Results
    $added.Add($object)
    $report.Add([pscustomobject]@{ Archive=$entry.Archive; Member=$member; RequiredBy=$symbol })
    foreach ($name in $members[$key].Defined) { [void]$defined.Add($name) }
    foreach ($name in $members[$key].Undefined) { $needed.Enqueue($name) }
  }
  New-Item -ItemType Directory -Force -Path $DestinationDirectory | Out-Null
  ConvertTo-Json -InputObject @($report) -Depth 3 | Set-Content -LiteralPath (Join-Path (Split-Path -Parent $DestinationDirectory) 'archive-members.json') -Encoding utf8NoBOM
  $added.ToArray()
}

function Invoke-RustObjectCombine {
  param(
    [string]$Python,
    [string]$CombineScript,
    [string]$RustTools,
    [string]$SymbolNames,
    [Parameter(Mandatory)][string[]]$Objects,
    [Parameter(Mandatory)][string]$OutputObject,
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  if ($Objects.Count -lt 2) { throw 'Rust object combine requires at least two object files.' }
  foreach ($object in $Objects) { if (-not (Test-Path -LiteralPath $object -PathType Leaf)) { throw "Rust input object missing: $object" } }
  $symbolArgs = if ($SymbolNames) { @('--symbols',$SymbolNames) } else { @() }
  if ($RustTools) {
    Invoke-Zero $Name $RustTools (@('combine') + $symbolArgs + $Objects + @($OutputObject)) $null $Commands $Results
  } else {
    Invoke-Zero $Name $Python (@($CombineScript,'combine') + $symbolArgs + $Objects + @($OutputObject)) $null $Commands $Results
  }
  if (-not (Test-Path -LiteralPath $OutputObject -PathType Leaf) -or (Get-Item -LiteralPath $OutputObject).Length -eq 0) {
    throw "Object combiner did not create $OutputObject"
  }
  $OutputObject
}

function Shorten-DelphiRustObject {
  param(
    [Parameter(Mandatory)][string]$Nm,
    [Parameter(Mandatory)][string]$Objcopy,
    [Parameter(Mandatory)][string]$InputObject,
    [Parameter(Mandatory)][string]$OutputObject,
    [Parameter(Mandatory)][string]$MapFile,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  $MaxSymbolBytes = 255
  if (-not (Test-Path -LiteralPath $InputObject -PathType Leaf)) { throw "Rust input object missing: $InputObject" }
  $output = & $Nm --no-demangle --format=posix -a $InputObject 2>&1
  if ($LASTEXITCODE -ne 0) { throw "llvm-nm failed inspecting long symbols in $InputObject" }
  $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($line in $output) {
    $parts = $line.ToString().Trim() -split '\s+'
    if ($parts.Count -ge 2 -and $parts[1].Length -eq 1) { [void]$names.Add($parts[0]) }
  }
  $longNames = @($names | Where-Object { [Text.Encoding]::UTF8.GetByteCount($_) -gt $MaxSymbolBytes } | Sort-Object)
  if ($longNames.Count -eq 0) {
    [IO.File]::WriteAllText($MapFile,'',[Text.Encoding]::ASCII)
    Copy-Item -LiteralPath $InputObject -Destination $OutputObject -Force
    return $OutputObject
  }
  $hasher = [Security.Cryptography.SHA256]::Create()
  $shortNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $mapLines = [Collections.Generic.List[string]]::new()
  try {
    foreach ($name in $longNames) {
      $digest = $hasher.ComputeHash([Text.Encoding]::UTF8.GetBytes($name))
      $replacement = '__r' + ([Convert]::ToHexString($digest).Substring(0,20).ToLowerInvariant())
      if ($names.Contains($replacement) -or -not $shortNames.Add($replacement)) { throw "short-symbol collision for $name" }
      $mapLines.Add("$name $replacement")
    }
  } finally { $hasher.Dispose() }
  [IO.File]::WriteAllLines($MapFile,$mapLines,[Text.Encoding]::ASCII)
  Invoke-Zero 'Shorten Rust symbols' $Objcopy @(('--redefine-syms=' + $MapFile),$InputObject,$OutputObject) $null $Commands $Results
  if (-not (Test-Path -LiteralPath $OutputObject -PathType Leaf)) { throw 'symbol shortening did not create its output object.' }
  $remaining = & $Nm --no-demangle --format=posix -a $OutputObject 2>&1
  if ($LASTEXITCODE -ne 0) { throw "llvm-nm failed validating shortened object $OutputObject" }
  $tooLong = @($remaining | ForEach-Object { ($_ -split '\s+')[0] } | Where-Object { [Text.Encoding]::UTF8.GetByteCount($_) -gt $MaxSymbolBytes })
  if ($tooLong.Count -gt 0) { throw "Long COFF names remain: $($tooLong -join ', ')" }
  $OutputObject
}

function Shorten-Win32RustObject {
  param([string]$Nm,[string]$Objcopy,[string]$InputObject,[string]$OutputObject,[string]$MapFile,[string]$Commands,[string]$Results)
  Shorten-DelphiRustObject @PSBoundParameters
}

function Get-WindowsExportProviders {
  param([string]$Arch, [string]$Dumpbin, [string[]]$Symbols)
  $windowsRoot = [Environment]::GetEnvironmentVariable('WINDIR')
  if ([string]::IsNullOrWhiteSpace($windowsRoot)) { $windowsRoot = 'C:\Windows' }
  $systemDirectory = Join-Path $windowsRoot $(if ($Arch -eq 'Win64') { 'System32' } else { 'SysWOW64' })
  $preferred = @('kernel32.dll','kernelbase.dll','ntdll.dll','ucrtbase.dll','msvcrt.dll','oleaut32.dll','user32.dll','advapi32.dll','bcryptprimitives.dll')
  $wanted = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($symbol in $Symbols) { [void]$wanted.Add($symbol) }
  $found = [Collections.Generic.List[object]]::new()
  foreach ($dll in $preferred) {
    $dllPath = Join-Path $systemDirectory $dll
    if (-not (Test-Path -LiteralPath $dllPath -PathType Leaf)) { throw "Windows import DLL missing for ${Arch}: $dllPath" }
    $output = & $Dumpbin /nologo /exports $dllPath 2>&1
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed reading exports from $dllPath" }
    foreach ($line in $output) {
      if ($line.ToString() -match '^\s*\d+\s+\S+\s+(?:[0-9A-Fa-f]{6,8}\s+)?(\S+?)(?:\s+\(forwarded to (.+)\))?\s*$' -and $wanted.Contains($Matches[1])) {
        $found.Add([pscustomobject]@{ Dll=$dll; Name=$Matches[1]; Forwarder=$Matches[2] })
      }
    }
  }
  $remaining = [Collections.Generic.HashSet[string]]::new($wanted,[StringComparer]::Ordinal)
  foreach ($provider in $found) { [void]$remaining.Remove($provider.Name) }
  foreach ($name in @($remaining)) {
    if ($Arch -eq 'Win32' -and $name -match '^_(.+?)(?:@[0-9]+)?$' -and $Matches[1] -cin @($found | ForEach-Object { $_.Name })) { [void]$remaining.Remove($name) }
  }
  if ($remaining.Count) {
    # Batch dumpbin inputs to avoid a process launch for every system DLL.
    $files = @(Get-ChildItem -LiteralPath $systemDirectory -Filter '*.dll' -File | Where-Object { $_.Name.ToLowerInvariant() -notin $preferred } | Sort-Object Name)
    $signature = $systemDirectory + '|' + (Get-Item -LiteralPath $Dumpbin).LastWriteTimeUtc.Ticks + '|' + (($files | ForEach-Object { "$($_.Name):$($_.Length):$($_.LastWriteTimeUtc.Ticks)" }) -join '|')
    $fingerprint = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($signature)))
    $cacheDirectory = Join-Path $PSScriptRoot '..\build\tools\windows-exports'
    $directoryKey = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($systemDirectory))).Substring(0,16)
    $cacheFile = Join-Path $cacheDirectory "$Arch-$directoryKey.json"
    $additional = [Collections.Generic.List[object]]::new()
    $cached = $null
    if (Test-Path -LiteralPath $cacheFile -PathType Leaf) {
      try { $cached = Get-Content -LiteralPath $cacheFile -Raw | ConvertFrom-Json } catch { $cached = $null }
    }
    if ($cached -and $cached.PSObject.Properties['Fingerprint'] -and $cached.PSObject.Properties['Exports'] -and $cached.Fingerprint -eq $fingerprint) {
      foreach ($entry in $cached.Exports) { $additional.Add($entry) }
    } else {
      for ($offset = 0; $offset -lt $files.Count; $offset += 64) {
        $last = [Math]::Min($offset + 63,$files.Count - 1)
        $paths = @($files[$offset..$last] | ForEach-Object { $_.FullName })
        $dll = $null
        & $Dumpbin /nologo /exports @paths 2>&1 | ForEach-Object {
          $line = $_.ToString()
          if ($line -match '^Dump of file (.+)$') { $dll = [IO.Path]::GetFileName($Matches[1]).ToLowerInvariant() }
          elseif ($dll -and $line -match '^\s*\d+\s+\S+\s+(?:[0-9A-Fa-f]{6,8}\s+)?(\S+?)(?:\s+\(forwarded to (.+)\))?\s*$') {
            $additional.Add([pscustomobject]@{ Dll=$dll; Name=$Matches[1]; Forwarder=$Matches[2] })
          }
        }
      }
      New-Item -ItemType Directory -Force -Path $cacheDirectory | Out-Null
      $temporary = Join-Path $cacheDirectory ([guid]::NewGuid().ToString('N') + '.json')
      try {
        @{ Fingerprint=$fingerprint; Exports=@($additional) } | ConvertTo-Json -Depth 4 -Compress | Set-Content -LiteralPath $temporary -Encoding utf8NoBOM
        [IO.File]::Move($temporary,$cacheFile,$true)
      } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary -Force }
      }
    }
    foreach ($entry in $additional) { if ($remaining.Contains($entry.Name)) { $found.Add($entry) } }
    foreach ($name in $remaining) {
      $providers = @($found | Where-Object { $_.Name -ceq $name } | Sort-Object Dll -Unique)
      foreach ($provider in $providers) {
        if ($provider.Forwarder -and $provider.Forwarder -match '^(.+)\.([^.]+)$') {
          $targetDll = $Matches[1] + '.dll'; $targetName = $Matches[2]
          if (@($providers | Where-Object { $_.Dll -ieq $targetDll -and $_.Name -ceq $targetName }).Count) { [void]$found.Remove($provider) }
        }
      }
      $providers = @($found | Where-Object { $_.Name -ceq $name } | Sort-Object Dll -Unique)
      if ($providers.Count -gt 1) { throw "Ambiguous native export $name in $($providers.Dll -join ', ')" }
    }
  }
  $found.ToArray()
}

function Prepare-WindowsNativeImports {
  param(
    [Parameter(Mandatory)][string]$UndefinedSymbols,
    [Parameter(Mandatory)][ValidateSet('Win32','Win64')][string]$Arch,
    [Parameter(Mandatory)][string]$Dumpbin,
    [Parameter(Mandatory)][string]$DirectMap,
    [Parameter(Mandatory)][string]$DelphiDeclarations,
    [string[]]$SkipSymbols = @()
  )
  if (-not (Test-Path -LiteralPath $UndefinedSymbols -PathType Leaf)) { throw "Undefined-symbol input missing: $UndefinedSymbols" }
  if (-not (Test-Path -LiteralPath $Dumpbin -PathType Leaf)) { throw "dumpbin missing: $Dumpbin" }
  $directProviderOrder = @('ucrtbase.dll','msvcrt.dll','kernel32.dll','kernelbase.dll','ntdll.dll','oleaut32.dll','user32.dll','advapi32.dll','bcryptprimitives.dll')
  $undefined = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($line in [IO.File]::ReadLines($UndefinedSymbols)) {
    if ($line -match '^\s*U\s+(\S+)\s*$' -and -not $Matches[1].StartsWith('__imp_',[StringComparison]::Ordinal)) {
      [void]$undefined.Add($Matches[1])
    }
  }
  $wanted = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($symbol in $undefined) {
    if ($symbol -match '^_*(?:R[NICMX]|ZN[0-9]|DelphiRust|emutls|chkstk|fltused)' -or $symbol -in @('memcpy','memcmp','memmove','memset','strlen','__aulldiv','__aullrem') -or $SkipSymbols -ccontains $symbol) { continue }
    [void]$wanted.Add($symbol)
    if ($Arch -eq 'Win32' -and $symbol.StartsWith('_')) {
      [void]$wanted.Add($symbol.Substring(1))
      if ($symbol -match '^_(.+)@[0-9]+$') { [void]$wanted.Add($Matches[1]) }
    }
  }
  $exports = @(Get-WindowsExportProviders -Arch $Arch -Dumpbin $Dumpbin -Symbols @($wanted))
  $symbolPairs = [Collections.Generic.List[object]]::new()
  $unresolvedNative = [Collections.Generic.List[string]]::new()
  $nativeNamePattern = '^(?:_*(?:Nt|Rtl|CxxFrameHandler|Reg|Create|Open|Close|Delete|Find|Get|Set|Read|Write|Query|Virtual|Heap|Fls|Tls|LoadLibrary|FreeLibrary|Wait|Sleep|Switch|Convert|Move|Remove|Process|BCrypt)|_*(?:floor|ceil|fmod|fma|pow|wcslen|atexit|all(div|rem)))'
  $staticRuntimeSymbols = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($name in @('memcpy','memcmp','memmove','memset','strlen','__chkstk','_chkstk','__aulldiv','__aullrem','__emutls_get_address','_fltused','__fltused')) { [void]$staticRuntimeSymbols.Add($name) }
  $aliasNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $aliasIndex = 1
  foreach ($symbol in @($undefined | Sort-Object)) {
    if ($staticRuntimeSymbols.Contains($symbol) -or $SkipSymbols -ccontains $symbol) { continue }
    $candidates = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    [void]$candidates.Add($symbol)
    if ($Arch -eq 'Win32' -and $symbol.StartsWith('_',[StringComparison]::Ordinal) -and -not $symbol.StartsWith('??',[StringComparison]::Ordinal)) {
      [void]$candidates.Add($symbol.Substring(1))
      if ($symbol -match '^_(.+)@[0-9]+$') { [void]$candidates.Add($Matches[1]) }
    }
    $providers = @($exports | Where-Object { $candidates.Contains($_.Name) } | Sort-Object Dll,Name -Unique)
    if ($providers.Count -gt 1) {
      $provider = $providers | Sort-Object @{Expression={ [array]::IndexOf($directProviderOrder,$_.Dll) }} | Select-Object -First 1
    } else { $provider = if ($providers.Count -eq 1) { $providers[0] } else { $null } }
    if ($providers.Count -eq 0) {
      $unresolvedNative.Add($symbol)
      $candidateText = @($candidates) -join ' '
      if ($symbol.StartsWith('??',[StringComparison]::Ordinal) -or $candidateText -match $nativeNamePattern) {
        throw "Native-looking undefined symbol $symbol has no verified export provider for $Arch."
      }
      continue
    }
    do { $alias = 'RustNativeImport{0:D4}' -f $aliasIndex; $aliasIndex++ } while ($undefined.Contains($alias) -or -not $aliasNames.Add($alias))
    $symbolPairs.Add([pscustomobject]@{ Symbol=$symbol; Alias=$alias; Dll=$provider.Dll; Export=$provider.Name })
  }
  $mapDirectory = Split-Path -Parent ([IO.Path]::GetFullPath($DirectMap))
  $declarationDirectory = Split-Path -Parent ([IO.Path]::GetFullPath($DelphiDeclarations))
  if ($mapDirectory -and -not (Test-Path -LiteralPath $mapDirectory -PathType Container)) { New-Item -ItemType Directory -Force -Path $mapDirectory | Out-Null }
  if ($declarationDirectory -and -not (Test-Path -LiteralPath $declarationDirectory -PathType Container)) { New-Item -ItemType Directory -Force -Path $declarationDirectory | Out-Null }
  $mapLines = foreach ($pair in $symbolPairs) { "$($pair.Symbol) $($pair.Alias)" }
  $declarationLines = foreach ($pair in $symbolPairs) { "procedure $($pair.Alias); cdecl; external '$($pair.Dll)' name '$($pair.Export)';" }
  [IO.File]::WriteAllLines($DirectMap,@($mapLines),[Text.Encoding]::ASCII)
  [IO.File]::WriteAllLines($DelphiDeclarations,@($declarationLines),[Text.UTF8Encoding]::new($false))
  Write-Output ("Prepared {0} direct native imports for {1}; {2} unresolved non-native symbols remain for Rust/Delphi link resolution." -f $symbolPairs.Count,$Arch,$unresolvedNative.Count)
}

function Prepare-WindowsImportSlots {
  param(
    [Parameter(Mandatory)][string]$UndefinedSymbols,
    [Parameter(Mandatory)][ValidateSet('Win32','Win64')][string]$Arch,
    [Parameter(Mandatory)][string]$Dumpbin,
    [Parameter(Mandatory)][string]$Bindings
  )
  if (-not (Test-Path -LiteralPath $UndefinedSymbols -PathType Leaf)) { throw "Undefined-symbol input missing: $UndefinedSymbols" }
  if (-not (Test-Path -LiteralPath $Bindings -PathType Leaf)) { throw "Staged bindings file missing: $Bindings" }
  if (-not (Test-Path -LiteralPath $Dumpbin -PathType Leaf)) { throw "dumpbin missing: $Dumpbin" }
  $undefined = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($line in [IO.File]::ReadLines($UndefinedSymbols)) {
    if ($line -match '^\s*U\s+__imp_([A-Za-z_][A-Za-z0-9_]*)\s*$') { [void]$undefined.Add($Matches[1]) }
  }
  if ($undefined.Count -eq 0) {
    [IO.File]::WriteAllLines($Bindings,@('procedure BindImports;','begin','end;'),[Text.UTF8Encoding]::new($false))
    return
  }
  $providerOrder = @('kernel32.dll','kernelbase.dll','ntdll.dll','ucrtbase.dll','msvcrt.dll','oleaut32.dll','user32.dll','advapi32.dll','bcryptprimitives.dll')
  $providers = @(Get-WindowsExportProviders -Arch $Arch -Dumpbin $Dumpbin -Symbols @($undefined))
  $providerByApi = @{}
  $missing = [Collections.Generic.List[string]]::new()
  foreach ($api in @($undefined | Sort-Object)) {
    $provider = $null
    $matches = @($providers | Where-Object { $_.Name -ceq $api } | Sort-Object @{Expression={ $rank = [array]::IndexOf($providerOrder,$_.Dll); if ($rank -lt 0) { 100 } else { $rank } }})
    if ($matches.Count) { $provider = $matches[0].Dll }
    if ($provider) { $providerByApi[$api] = $provider } else { $missing.Add($api) }
  }
  if ($missing.Count -gt 0) { throw "Windows import slots absent from actual ${Arch} exports: $($missing -join ', ')" }
  $decls = foreach ($api in @($undefined | Sort-Object)) { "  __imp_${api}: Pointer;" }
  $assignments = foreach ($api in @($undefined | Sort-Object)) {
    $dll = $providerByApi[$api]
    "  Module := LoadLibraryA('$dll');"
    "  if Module = 0 then begin Writeln('Missing module: $dll'); Flush(Output); ExitProcess(70); end;"
    "  __imp_${api} := GetProcAddress(Module, '$api');"
    "  if __imp_${api} = nil then begin Writeln('Missing import: $dll!$api'); Flush(Output); ExitProcess(70); end;"
  }
  $lines = @('var') + @($decls) + @('procedure BindImports;','var','  Module: HMODULE;','begin') + @($assignments) + @('end;')
  [IO.File]::WriteAllLines($Bindings,$lines,[Text.UTF8Encoding]::new($false))
}

function Convert-Win32RustSymbols {
  param(
    [Parameter(Mandatory)][string]$Nm,
    [Parameter(Mandatory)][string]$Objcopy,
    [Parameter(Mandatory)][string]$OriginalObject,
    [Parameter(Mandatory)][string]$Object,
    [Parameter(Mandatory)][string]$RenameFile,
    [Parameter(Mandatory)][string]$OriginalUndefinedLog,
    [Parameter(Mandatory)][string]$UndefinedLog,
    [Parameter(Mandatory)][string]$Bindings,
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string[]]$StrippedSymbols,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results,
    [switch]$SkipBindings
  )
  Invoke-Zero "$Name inspect original symbols" $Nm @('-u',$OriginalObject) $OriginalUndefinedLog $Commands $Results
  $renames = foreach ($line in Get-Content $OriginalUndefinedLog) {
    $symbol = ($line -split '\s+')[-1]; $new = $symbol
    if ($symbol -match '^__imp__(.+)@\d+$') { $new = '__imp_' + $Matches[1] }
    if ($symbol -in $StrippedSymbols) { $new = $symbol.Substring(1) }
    if ($new -ne $symbol) { "$symbol $new" }
  }
  if (@($renames).Count -gt 0) { $renames | Set-Content -Encoding ascii $RenameFile }
  else { [IO.File]::WriteAllText($RenameFile,'',[Text.Encoding]::ASCII) }
  Invoke-Zero "$Name normalize symbols" $Objcopy @(('--redefine-syms=' + $RenameFile),$OriginalObject,$Object) (Join-Path $Results "$Name-normalize-symbols.log") $Commands $Results
  Invoke-Zero "$Name inspect imports" $Nm @('-u',$Object) $UndefinedLog $Commands $Results
  if (-not $SkipBindings) { Write-Bindings $UndefinedLog $Bindings }
}

function Write-DelphiRustRuntime {
  param(
    [Parameter(Mandatory)][string]$Template,
    [Parameter(Mandatory)][string]$NativeDeclarations,
    [switch]$Startup,
    [Parameter(Mandatory)][string]$Output
  )
  foreach ($path in @($Template,$NativeDeclarations)) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Runtime input missing: $path" }
  }
  $source = [IO.File]::ReadAllText($Template)
  if ($Startup) { $source += "`r`n" + [IO.File]::ReadAllText((Join-Path (Split-Path -Parent $Template) 'startup.inc')) }
  $imports = [IO.File]::ReadAllText($NativeDeclarations)
  [IO.File]::WriteAllText($Output,$source + "`r`n" + $imports,[Text.UTF8Encoding]::new($false))
}

function Prepare-DelphiRustStaticObject {
  param(
    [Parameter(Mandatory)][ValidateSet('Win32','Win64')][string]$Arch,
    [Parameter(Mandatory)][string]$RustArchive,
    [Parameter(Mandatory)][string]$EntrySymbol,
    [switch]$PanicUnwind,
    [switch]$RuntimeStartup,
    [string[]]$SupportSymbols = @(),
    [string[]]$WeakSupportSymbols = @(),
    [string[]]$MsvcCrtMembers = @(),
    [string[]]$NativeArchives = @(),
    [Parameter(Mandatory)][string]$WorkDirectory,
    [Parameter(Mandatory)][string]$OutputObject,
    [Parameter(Mandatory)][string]$UndefinedSymbols,
    [Parameter(Mandatory)][string]$Bindings,
    [Parameter(Mandatory)][string]$NativeDeclarations,
    [Parameter(Mandatory)][string]$RuntimeTemplate,
    [Parameter(Mandatory)][string]$RuntimeInclude,
    [Parameter(Mandatory)][string]$ArchiveTool,
    [Parameter(Mandatory)][string]$Nm,
    [Parameter(Mandatory)][string]$Objcopy,
    [string]$Python,
    [string]$CoffScript,
    [string]$ValidateBindingsScript,
    [string]$RustTools,
    [Parameter(Mandatory)][string]$Dumpbin,
    [Parameter(Mandatory)][string]$Commands,
    [Parameter(Mandatory)][string]$Results
  )
  $required = @($RustArchive,$ArchiveTool,$Nm,$Objcopy,$Dumpbin,$Bindings,$RuntimeTemplate)
  if ($RustTools) { $required += $RustTools } else { $required += @($Python,$CoffScript,$ValidateBindingsScript) }
  foreach ($path in $required) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Required Rust static-link input missing: $path" }
  }
  New-Item -ItemType Directory -Force -Path $WorkDirectory | Out-Null
  $mainMember = Find-ArchiveMemberBySymbol -Nm $Nm -Archive $RustArchive -Symbol $EntrySymbol -SymbolType T -Arch $Arch
  $mainObject = Extract-ArchiveMember -ArchiveTool $ArchiveTool -Archive $RustArchive -Member $mainMember -DestinationDirectory $WorkDirectory -Name 'Extract Rust host entry object' -Commands $Commands -Results $Results
  $supportObjects = [Collections.Generic.List[string]]::new()
  $toolDirectory = Join-Path $PSScriptRoot '..\tools\python'
  if ($PanicUnwind) {
    $typeInfoDirectory = Join-Path $WorkDirectory 'typeinfo'
    New-Item -ItemType Directory -Force -Path $typeInfoDirectory | Out-Null
    foreach ($name in @('typeinfo.obj','typeinfo-original.obj','sizeddelete.obj','delete.obj','typeinfo-provenance.json')) {
      $previous = Join-Path $typeInfoDirectory $name
      if (Test-Path -LiteralPath $previous) { Remove-Item -LiteralPath $previous -Force }
    }
    $vcTools = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $Dumpbin) '..\..\..'))
    $crtArch = if ($Arch -eq 'Win64') { 'x64' } else { 'x86' }
    $options = @('--arch',$Arch.ToLowerInvariant(),'--libcmt',(Join-Path $vcTools "lib\$crtArch\libcmt.lib"),'--llvm-ar',$ArchiveTool,'--build-root',$typeInfoDirectory)
    if ($RustTools) {
      Invoke-Zero 'Extract CRT unwind support' $RustTools (@('extract-typeinfo') + $options) $null $Commands $Results
    } else {
      Invoke-Zero 'Extract CRT unwind support' $Python (@((Join-Path $toolDirectory 'extract_typeinfo.py')) + $options) $null $Commands $Results
    }
    foreach ($name in @('typeinfo.obj','sizeddelete.obj','delete.obj')) { $supportObjects.Add((Join-Path $typeInfoDirectory $name)) }
  }

  foreach ($symbol in $SupportSymbols) {
    $member = Find-ArchiveMemberBySymbol -Nm $Nm -Archive $RustArchive -Symbol $symbol -SymbolType T -Arch $Arch
    $object = Extract-ArchiveMember -ArchiveTool $ArchiveTool -Archive $RustArchive -Member $member -DestinationDirectory (Join-Path $WorkDirectory 'support') -Name "Extract Rust support object for $symbol" -Commands $Commands -Results $Results
    $supportObjects.Add($object)
  }
  foreach ($symbol in $WeakSupportSymbols) {
    $member = Find-ArchiveMemberBySymbol -Nm $Nm -Archive $RustArchive -Symbol $symbol -SymbolType W -Arch $Arch
    $object = Extract-ArchiveMember -ArchiveTool $ArchiveTool -Archive $RustArchive -Member $member -DestinationDirectory (Join-Path $WorkDirectory 'support') -Name "Extract weak Rust support object for $symbol" -Commands $Commands -Results $Results
    $supportObjects.Add($object)
  }
  foreach ($memberName in $MsvcCrtMembers) {
    $vcTools = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $Dumpbin) '..\..\..'))
    $crtArch = if ($Arch -eq 'Win64') { 'x64' } else { 'x86' }
    $crtArchive = Join-Path $vcTools "lib\$crtArch\libcmt.lib"
    $member = Find-ArchiveMember -ArchiveTool $ArchiveTool -Archive $crtArchive -Pattern ([regex]::Escape($memberName) + '$')
    $object = Extract-ArchiveMember -ArchiveTool $ArchiveTool -Archive $crtArchive -Member $member -DestinationDirectory (Join-Path $WorkDirectory 'crt') -Name "Extract MSVC CRT object $memberName" -Commands $Commands -Results $Results
    $supportObjects.Add($object)
  }
  $automaticObjects = @(Resolve-RustArchiveMembers -ArchiveTool $ArchiveTool -Nm $Nm -Archive $RustArchive -AdditionalArchives $NativeArchives -Objects (@($mainObject) + @($supportObjects)) -DestinationDirectory (Join-Path $WorkDirectory 'resolved') -Commands $Commands -Results $Results)
  $combineInputs = @($mainObject) + @($supportObjects) + $automaticObjects
  if ($Arch -eq 'Win32') {
    $normalizedInputs = [Collections.Generic.List[string]]::new()
    for ($index = 0; $index -lt $combineInputs.Count; $index++) {
      $inputObject = $combineInputs[$index]
      $sections = @(& $Nm --no-demangle --format=just-symbols -a $inputObject 2>&1)
      if ($LASTEXITCODE -ne 0) { throw "Could not inspect Win32 sections: $inputObject" }
      if ($PanicUnwind -and '.xdata' -cin $sections) {
        $merged = Join-Path $WorkDirectory "rust-xdata-$index.obj"
        if ($RustTools) {
          Invoke-Zero 'Merge Win32 xdata' $RustTools @('merge-xdata',$inputObject,$merged) $null $Commands $Results
          Invoke-Zero 'Validate Win32 xdata' $RustTools @('validate-xdata','--corrupt-demo',$inputObject,$merged) $null $Commands $Results
        } else {
          Invoke-Zero 'Merge Win32 xdata' $Python @((Join-Path $toolDirectory 'merge_xdata.py'),$inputObject,$merged) $null $Commands $Results
          Invoke-Zero 'Validate Win32 xdata' $Python @((Join-Path $toolDirectory 'check_xdata_merge.py'),'--corrupt-demo',$inputObject,$merged) $null $Commands $Results
        }
        $inputObject = $merged
      }
      $normalized = Join-Path $WorkDirectory "rust-normalized-$index.obj"
      Convert-Win32RustSymbols -Nm $Nm -Objcopy $Objcopy -OriginalObject $inputObject -Object $normalized -RenameFile (Join-Path $WorkDirectory "normalize-$index.txt") -OriginalUndefinedLog (Join-Path $WorkDirectory "undefined-original-$index.txt") -UndefinedLog (Join-Path $WorkDirectory "undefined-normalized-$index.txt") -Bindings $Bindings -Name "Rust object $index" -StrippedSymbols @('_DelphiRustAlloc','_DelphiRustAllocZeroed','_DelphiRustDealloc','_DelphiRustRealloc','_memcpy','_memcmp','_memset','_memmove','_strlen','___emutls_get_address','___CxxFrameHandler3') -Commands $Commands -Results $Results -SkipBindings
      $normalizedInputs.Add($normalized)
    }
    $combineInputs = @($normalizedInputs)
  }
  $rustMainForCombine = $combineInputs[0]
  $combinedObject = Join-Path $WorkDirectory 'rust-combined.obj'
  $displayNames = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
  $originalNames = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
  foreach ($inputObject in $combineInputs) {
    $rawNames = @(& $Nm --no-demangle --no-sort --format=just-symbols -a $inputObject 2>&1)
    if ($LASTEXITCODE -ne 0) { throw "Could not read original symbol names: $inputObject" }
    $readableNames = @(& $Nm --demangle --no-sort --format=just-symbols -a $inputObject 2>&1)
    if ($LASTEXITCODE -ne 0 -or $rawNames.Count -ne $readableNames.Count) { throw "LLVM demangled symbol rows differ: $inputObject" }
    for ($i = 0; $i -lt $rawNames.Count; $i++) {
      $name = $rawNames[$i].ToString()
      $displayNames[$name] = $readableNames[$i].ToString()
      $originalNames[$name] = $name
    }
  }
  $combineNames = Join-Path $WorkDirectory 'combined-symbol-names.json'

  if ($combineInputs.Count -gt 1) {
    Invoke-RustObjectCombine -Python $Python -CombineScript $CoffScript -RustTools $RustTools -Objects $combineInputs -SymbolNames $combineNames -OutputObject $combinedObject -Name "Combine $Arch Rust and static CRT objects" -Commands $Commands -Results $Results | Out-Null
  } else { Copy-Item -LiteralPath $rustMainForCombine -Destination $combinedObject -Force }
  if ($combineInputs.Count -gt 1) {
    $aliases = Get-Content -LiteralPath $combineNames -Raw | ConvertFrom-Json -AsHashtable
    foreach ($alias in $aliases.Keys) {
      $original = $aliases[$alias]
      $originalNames[$alias] = $original
      $displayNames[$alias] = if ($displayNames.ContainsKey($original)) { $displayNames[$original] } else { $original }
    }
  }
  $shortObject = Join-Path $WorkDirectory 'rust-short.obj'
  Shorten-DelphiRustObject -Nm $Nm -Objcopy $Objcopy -InputObject $combinedObject -OutputObject $shortObject -MapFile (Join-Path $WorkDirectory 'long-symbols.map') -Commands $Commands -Results $Results | Out-Null
  $combinedObject = $shortObject
  $renames = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
  foreach ($line in [IO.File]::ReadLines((Join-Path $WorkDirectory 'long-symbols.map'))) {
    $fields = $line -split '\s+'
    if ($fields.Count -ne 2) { throw "Invalid symbol rename: $line" }
    $renames[$fields[0]] = $fields[1]
  }
  $symbolNames = Join-Path $WorkDirectory 'symbol-names.json'
  foreach ($name in $renames.Keys) {
    $originalNames[$renames[$name]] = $originalNames[$name]
    $displayNames[$renames[$name]] = $displayNames[$name]
  }
  $linkedNames = @(& $Nm --no-demangle --no-sort --format=just-symbols -a $combinedObject 2>&1)
  if ($LASTEXITCODE -ne 0) { throw "Could not read linked symbol names: $combinedObject" }
  $debugNames = foreach ($name in @($linkedNames | Sort-Object -Unique)) {
    if ($originalNames.ContainsKey($name) -and ($originalNames[$name] -ne $name -or $displayNames[$name] -ne $name)) {
      [pscustomobject]@{ Linked = $name; Original = $originalNames[$name]; Display = $displayNames[$name] }
    }
  }
  ConvertTo-Json -InputObject @($debugNames) -Depth 3 | Set-Content -LiteralPath $symbolNames -Encoding utf8NoBOM

  Invoke-Zero "Inspect $Arch combined undefined symbols" $Nm @('-u',$combinedObject) $UndefinedSymbols $Commands $Results
  $definedLog = Join-Path $WorkDirectory 'combined-defined-symbols.txt'
  Invoke-Zero "Inspect $Arch combined defined symbols" $Nm @('--defined-only',$combinedObject) $definedLog $Commands $Results
  $definedSymbols = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($line in [IO.File]::ReadLines($definedLog)) {
    if ($line -match '^\s*(?:[0-9A-Fa-f]+\s+)?[A-Za-z]\s+(\S+)\s*$') { [void]$definedSymbols.Add($Matches[1]) }
  }
  $unresolvedLines = [Collections.Generic.List[string]]::new()
  foreach ($line in [IO.File]::ReadLines($UndefinedSymbols)) {
    if ($line -match '^\s*U\s+(\S+)\s*$' -and -not $definedSymbols.Contains($Matches[1])) { $unresolvedLines.Add($line) }
  }
  [IO.File]::WriteAllLines($UndefinedSymbols,$unresolvedLines,[Text.UTF8Encoding]::new($false))
  $directMap = Join-Path $WorkDirectory 'native-direct-symbols.map'
  $runtimeSymbols = if ($PanicUnwind) { @('__CxxFrameHandler3') } else { @() }
  Prepare-WindowsNativeImports -UndefinedSymbols $UndefinedSymbols -Arch $Arch -Dumpbin $Dumpbin -DirectMap $directMap -DelphiDeclarations $NativeDeclarations -SkipSymbols $runtimeSymbols | Out-Null
  Write-DelphiRustRuntime -Startup:$RuntimeStartup -Template $RuntimeTemplate -NativeDeclarations $NativeDeclarations -Output $RuntimeInclude
  Prepare-WindowsImportSlots -UndefinedSymbols $UndefinedSymbols -Arch $Arch -Dumpbin $Dumpbin -Bindings $Bindings
  if ($RustTools) {
    Invoke-Zero "Validate $Arch generated imports" $RustTools @('validate-bindings',$UndefinedSymbols,$Bindings) $null $Commands $Results
  } else {
    Invoke-Zero "Validate $Arch generated imports" $Python @($ValidateBindingsScript,$UndefinedSymbols,$Bindings) $null $Commands $Results
  }
  $pdataCount = 0
  if ($Arch -eq 'Win64') {
    if ($RustTools) {
      Invoke-Zero 'Prepare Win64 Rust exception metadata' $RustTools @('object',$combinedObject,$OutputObject) (Join-Path $Results 'prepare-rust-object.log') $Commands $Results
    } else {
      Invoke-Zero 'Prepare Win64 Rust exception metadata' $Python @($CoffScript,'object',$combinedObject,$OutputObject) (Join-Path $Results 'prepare-rust-object.log') $Commands $Results
    }
    $pdataCount = [int](Get-Content -Raw (Join-Path $Results 'prepare-rust-object.log')).Trim()
    if ($pdataCount -le 0) { throw "Invalid derived Win64 pdata count: $pdataCount" }
  } else {
    Copy-Item -LiteralPath $combinedObject -Destination $OutputObject -Force
  }
  if ((Get-Item -LiteralPath $directMap).Length -gt 0) {
    $mappedObject = Join-Path $WorkDirectory 'rust-native-mapped.obj'
    Invoke-Zero "Map $Arch native direct imports" $Objcopy @(('--redefine-syms=' + $directMap),$OutputObject,$mappedObject) $null $Commands $Results
    Copy-Item -LiteralPath $mappedObject -Destination $OutputObject -Force
  }
  [pscustomobject]@{
    MainObject = $mainObject
    CombinedObject = $combinedObject
    FinalObject = $OutputObject
    UndefinedSymbols = $UndefinedSymbols
    DirectMap = $directMap
    NativeDeclarations = $NativeDeclarations
    RuntimeInclude = $RuntimeInclude
    SymbolNames = $symbolNames
    DerivedPdata = $pdataCount
  }
}

function Invoke-Win64ObjectPrepare {
  param(
    [Parameter(Mandatory)][string]$Nm,
    [string]$Python,
    [string]$PrepareScript,
    [string]$RustTools,
    [Parameter(Mandatory)][string]$OriginalObject,
    [Parameter(Mandatory)][string]$Object,
    [Parameter(Mandatory)][string]$Undefined,
    [Parameter(Mandatory)][string]$Bindings,
    [Parameter(Mandatory)][string]$InspectLog,
    [Parameter(Mandatory)][string]$Results,
    [Parameter(Mandatory)][string]$Commands
  )
  Invoke-Zero 'Inspect Rust imports' $Nm @('-u',$OriginalObject) $InspectLog $Commands $Results
  Get-Content $InspectLog | Set-Content -Encoding utf8 $Undefined
  if ($RustTools) {
    Invoke-Zero 'Validate bindings' $RustTools @('validate-bindings',$Undefined,$Bindings) $null $Commands $Results
    Invoke-Zero 'Prepare Rust object' $RustTools @('object',$OriginalObject,$Object) (Join-Path $Results 'prepare-rust-object.log') $Commands $Results
  } else {
    Invoke-Zero 'Validate bindings' $Python @('validate_bindings.py',$Undefined,$Bindings) $null $Commands $Results
    Invoke-Zero 'Prepare Rust object' $Python @($PrepareScript,'object',$OriginalObject,$Object) (Join-Path $Results 'prepare-rust-object.log') $Commands $Results
  }
  $count = [int](Get-Content -Raw (Join-Path $Results 'prepare-rust-object.log')).Trim()
  if ($count -le 0) { throw "Invalid derived pdata count: $count" }
  $count
}

function Invoke-Win64HostGate {
  param(
    [Parameter(Mandatory)][string]$WorkingDirectory,
    [string]$Python,
    [string]$PrepareScript,
    [string]$RustTools,
    [switch]$PanicUnwind,
    [Parameter(Mandatory)][string]$OriginalObject,
    [Parameter(Mandatory)][string]$InputExe,
    [Parameter(Mandatory)][string]$MergedExe,
    [Parameter(Mandatory)][string]$Map,
    [Parameter(Mandatory)][int]$DerivedPdata,
    [string]$RdataCheck,
    [string]$MetadataCheck,
    [string]$DirectMap,
    [string]$NativeDeclarations,
    [Parameter(Mandatory)][string]$Results,
    [Parameter(Mandatory)][string]$Commands
  )
  $rdataCommand = if ($PanicUnwind) { 'validate-unwind-rdata' } else { 'validate-rdata' }
  $metadataCommand = if ($PanicUnwind) { 'validate-unwind' } else { 'validate-metadata' }
  if ($PanicUnwind) {
    $RdataCheck = Join-Path $PSScriptRoot '..\tools\python\check_unwind_rdata_refs.py'
    $MetadataCheck = Join-Path $PSScriptRoot '..\tools\python\independent_validate_unwind.py'
  }
  Push-Location $WorkingDirectory
  try {
    if ($RustTools) {
      Invoke-Zero 'Merge exception directory' $RustTools @('exe',$InputExe,$MergedExe,"$DerivedPdata") $null $Commands $Results
      Invoke-Zero 'Rdata reference corruption control' $RustTools @($rdataCommand,'--corrupt-demo',$OriginalObject,$MergedExe,$Map) $null $Commands $Results
    } else {
      Invoke-Zero 'Merge exception directory' $Python @($PrepareScript,'exe',$InputExe,$MergedExe,"$DerivedPdata") $null $Commands $Results
      Invoke-Zero 'Rdata reference corruption control' $Python @($RdataCheck,'--corrupt-demo',$OriginalObject,$MergedExe,$Map) $null $Commands $Results
    }
    $metadataArgs = @($MetadataCheck,'--corrupt-demo',$OriginalObject,$MergedExe,$Map,$InputExe)
    if (-not $PanicUnwind -and ($DirectMap -or $NativeDeclarations)) {
      if (-not $DirectMap -or -not $NativeDeclarations) { throw 'Metadata alias validation requires both DirectMap and NativeDeclarations.' }
      $metadataArgs += @($DirectMap,$NativeDeclarations)
    }
    if ($RustTools) {
      Invoke-Zero 'Metadata corruption controls' $RustTools (@($metadataCommand) + $metadataArgs[1..($metadataArgs.Count - 1)]) $null $Commands $Results
    } else {
      Invoke-Zero 'Metadata corruption controls' $Python $metadataArgs $null $Commands $Results
    }
  } finally {
    Pop-Location
  }
}

function Publish-DelphiRustSymbols {
  param(
    [Parameter(Mandatory)][string]$Map,
    [Parameter(Mandatory)][string]$SymbolNames,
    [Parameter(Mandatory)][string]$Application,
    [string]$Map2Pdb,
    [string]$Commands,
    [string]$Results
  )
  $names = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
  foreach ($item in @(Get-Content -LiteralPath $SymbolNames -Raw | ConvertFrom-Json)) {
    if ($names.ContainsKey($item.Linked) -and $names[$item.Linked] -ne $item.Display) { throw "Conflicting debug names for $($item.Linked)" }
    $names[$item.Linked] = $item.Display
  }
  $linkerMap = [IO.Path]::ChangeExtension($Map,'.linker.map')
  Copy-Item -LiteralPath $Map -Destination $linkerMap -Force
  $lines = foreach ($line in [IO.File]::ReadLines($linkerMap)) {
    if ($line -match '^(\s*[0-9A-Fa-f]{4}:[0-9A-Fa-f]+\s+)(\S+)(.*)$') {
      $prefix, $symbol, $suffix = $Matches[1], $Matches[2], $Matches[3]
      $short = if ($symbol.Contains('...')) { $symbol.Substring($symbol.LastIndexOf('...',[StringComparison]::Ordinal)+3) } elseif ($symbol.Contains('.')) { $symbol.Substring($symbol.LastIndexOf('.')+1) } else { $symbol }
      if ($names.ContainsKey($symbol)) { $line = $prefix + $names[$symbol] + $suffix }
      elseif ($names.ContainsKey($short)) { $line = $prefix + $names[$short] + $suffix }
    }
    $line
  }
  [IO.File]::WriteAllLines($Map,@($lines),[Text.UTF8Encoding]::new($false))
  $applicationMap = [IO.Path]::ChangeExtension($Application,'.map')
  if ([IO.Path]::GetFullPath($applicationMap) -ne [IO.Path]::GetFullPath($Map)) { Copy-Item -LiteralPath $Map -Destination $applicationMap -Force }
  Copy-Item -LiteralPath $SymbolNames -Destination ([IO.Path]::ChangeExtension($Application,'.symbols.json')) -Force
  if ($Map2Pdb) {
    if (-not $Results) { $Results = Split-Path -Parent ([IO.Path]::GetFullPath($Application)) }
    if (-not $Commands) { $Commands = Join-Path $Results 'symbols-commands.log' }
    $pdb = [IO.Path]::ChangeExtension($Application,'.pdb')
    Invoke-Zero 'Bind mixed Delphi Rust PDB' $Map2Pdb @("-pdb:$pdb","-bind:$Application",$applicationMap) $null $Commands $Results
    if (-not (Test-Path -LiteralPath $pdb -PathType Leaf) -or (Get-Item -LiteralPath $pdb).Length -eq 0) {
      throw "MAP-to-PDB conversion did not create $pdb"
    }
  }

}

function Invoke-Win64ImageReport {
  param(
    [Parameter(Mandatory)][string]$Dumpbin,
    [Parameter(Mandatory)][string]$Image,
    [Parameter(Mandatory)][string]$Results,
    [Parameter(Mandatory)][string]$Commands,
    [switch]$AllowAdvapi32
  )
  Invoke-Zero 'Dump unwind metadata' $Dumpbin @('/unwindinfo',$Image) $null $Commands $Results
  Invoke-Zero 'Dump dependencies' $Dumpbin @('/dependents',$Image) $null $Commands $Results
  $dependencyNames = @(Get-Content (Join-Path $Results 'dump-dependencies.log') | ForEach-Object { if ($_ -match '^\s+([A-Za-z0-9_.-]+\.(?:dll|bpl))\s*$') { $Matches[1].ToLowerInvariant() } } | Sort-Object -Unique)
  $allowedDependencies = @('kernel32.dll','oleaut32.dll','msvcrt.dll','ntdll.dll','user32.dll')
  if ($AllowAdvapi32) { $allowedDependencies += 'advapi32.dll' }
  if (($dependencyNames.Count -eq 0) -or ('kernel32.dll' -notin $dependencyNames)) { throw 'Dependency output did not contain the expected kernel32.dll import' }
  $unexpectedDependencies = @($dependencyNames | Where-Object { $_ -notin $allowedDependencies })
  if ($unexpectedDependencies.Count) { throw "Unexpected dependency: $($unexpectedDependencies -join ', ')" }
}

function Invoke-PanicGate {
  param(
    [Parameter(Mandatory)][string]$WorkingDirectory,
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$ExecutableLabel,
    [Parameter(Mandatory)][string]$CommandLabel,
    [Parameter(Mandatory)][string]$LogPrefix,
    [Parameter(Mandatory)][string]$Results,
    [Parameter(Mandatory)][string]$Commands,
    [switch]$RequireTenFrames,
    [switch]$RequireNumericFrame,
    [switch]$IncludePanicWord
  )
  $priorBacktrace = $env:RUST_BACKTRACE
  Push-Location $WorkingDirectory
  try {
    foreach ($mode in @(@('short','1'),@('full','full'))) {
      $panicName, $setting = $mode
      $log = Join-Path $Results "$LogPrefix-$panicName.log"
      $commandName = if ($IncludePanicWord) { "$CommandLabel panic $panicName" } else { "$CommandLabel $panicName" }
      Add-Content $Commands ("COMMAND {0}: RUST_BACKTRACE={1} exe={2} args=--panic" -f $commandName,$setting,$ExecutableLabel)
      $env:RUST_BACKTRACE = $setting
      $saved = $ErrorActionPreference
      $global:LASTEXITCODE = $null
      try {
        $ErrorActionPreference = 'Continue'
        & $Executable --panic *> $log
        $code = $LASTEXITCODE
      } finally {
        $ErrorActionPreference = $saved
      }
      Add-Content $Commands ("EXIT {0}: {1}" -f $commandName,$code)
      if ($code -ne -1073740791) { throw "Panic $panicName expected 0xC0000409, got $code" }
      if (-not (Select-String -LiteralPath $log -SimpleMatch 'intentional Rust panic from Delphi integration test' -Quiet)) { throw "Panic $panicName payload missing" }
      if ($panicName -eq 'full') {
        if ($RequireTenFrames) {
          $frames = @(Select-String -LiteralPath $log -Pattern '^\s*\d+:\s+0x[0-9a-f]+' -AllMatches).Count
          if ($frames -lt 10) { throw "Full panic backtrace has only $frames frames" }
        }
        if ($RequireNumericFrame -and -not (Select-String -LiteralPath $log -Pattern '^\s+0:\s+0x[0-9a-f]+' -Quiet)) { throw 'Full panic numeric frame missing' }
      }
    }
  } finally {
    $env:RUST_BACKTRACE = $priorBacktrace
    Pop-Location
  }
}

Export-ModuleMember -Function Get-DelphiRustMap2Pdb,Publish-DelphiRustSymbols,Shorten-DelphiRustObject,Invoke-Zero,Test-AllocatorSource,Test-AllocatorCounts,Write-SourceHashes,Write-Bindings,Check-Dependencies,Get-RustCodegenObject,Find-ArchiveMember,Find-ArchiveMemberBySymbol,Extract-ArchiveMember,Invoke-RustObjectCombine,Shorten-Win32RustObject,Prepare-WindowsNativeImports,Prepare-WindowsImportSlots,Convert-Win32RustSymbols,Prepare-DelphiRustStaticObject,Invoke-Win64ObjectPrepare,Invoke-Win64HostGate,Invoke-Win64ImageReport,Invoke-PanicGate,Write-DelphiRustRuntime
