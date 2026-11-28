param(
 [Parameter(Mandatory=$true)][string]$Root,
 [Parameter(Mandatory=$true)][string]$Peer,
 [Parameter(Mandatory=$true)][string]$RemoteComputer,
 [Parameter(Mandatory=$true)][string]$RemoteRoot,
 [Parameter(Mandatory=$true)][string]$IdentityFile
)
# Explicit operator invocation only. Both endpoints must run R3E or later.
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
if($Peer -notmatch '^[A-Za-z0-9._-]+@100\.[0-9]+\.[0-9]+\.[0-9]+$' -or $RemoteComputer -notmatch '^[A-Za-z0-9-]+$' -or $RemoteRoot -notmatch '^[A-Z]:/[A-Za-z0-9_/-]+$' -or $RemoteRoot -match '//'){throw 'expected explicit private peer and dedicated lab root'}
$Root=(Resolve-Path -LiteralPath $Root).Path
$exe=Join-Path $Root 'federation_bundle.exe'
if(!(Test-Path -LiteralPath $exe) -or !(Test-Path -LiteralPath (Join-Path $Root 'federation-authors.json')) -or !(Test-Path -LiteralPath $IdentityFile)){throw 'lab configuration missing'}
$common=@('-i',$IdentityFile,'-o','IdentitiesOnly=yes','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes','-o','ConnectTimeout=10','-o','ServerAliveInterval=10','-o','ServerAliveCountMax=2')
$lock=[IO.File]::Open((Join-Path $Root 'exchange.lock'),[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
$id=[Guid]::NewGuid().ToString('N')
$names=@("r3e-$id-left-inventory.json","r3e-$id-right-inventory.json","r3e-$id-left-delta.json","r3e-$id-right-delta.json","r3e-$id-left-final.json","r3e-$id-right-final.json")
$li,$ri,$ld,$rd,$lf,$rf=$names
function Local([string]$name){Join-Path $Root $name}
$prefix='$ErrorActionPreference="Stop";$ProgressPreference="SilentlyContinue";if($env:COMPUTERNAME -ne "'+$RemoteComputer+'"){throw "wrong host"};Set-Location -LiteralPath "'+$RemoteRoot+'";if(!(Test-Path -LiteralPath "federation-authors.json")){throw "missing lab policy"};'
function Remote([string]$body){
 $e=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($prefix+$body))
 & ssh @common $Peer "powershell -NoProfile -NonInteractive -EncodedCommand $e"
 if($LASTEXITCODE){throw 'remote command failed'}
}
function InvokeLocal([string[]]$Arguments){
 & $exe @Arguments
 if($LASTEXITCODE){throw 'local bundle operation failed'}
}
function Upload([string]$name){
 & scp @common (Local $name) ($Peer+':'+$RemoteRoot+'/'+$name)
 if($LASTEXITCODE){throw 'upload failed'}
}
function Download([string]$name,[int64]$limit){
 & scp @common ($Peer+':'+$RemoteRoot+'/'+$name) (Local $name)
 if($LASTEXITCODE -or (Get-Item -LiteralPath (Local $name)).Length -gt $limit){throw 'download failed or exceeded bound'}
}
try{
 if(@(Get-ChildItem -LiteralPath $Root -File|Where-Object {$_.Name -match '^r3e-[a-f0-9]{32}-[a-z-]+\.json$'}).Count -ge 12){throw 'local staging budget exceeded; operator review required'}
 Remote 'if(@(Get-ChildItem -File|Where-Object {$_.Name -match "^r3e-[a-f0-9]{32}-[a-z-]+\.json$"}).Count -ge 12){throw "remote staging budget exceeded"}'
 InvokeLocal @('--inventory',$Root,(Local $li))
 Remote ('& ".\federation_bundle.exe" --inventory . "'+$ri+'";exit $LASTEXITCODE')
 Download $ri 2MB
 Upload $li
 InvokeLocal @('--delta',$Root,(Local $ri),(Local $ld))
 Remote ('& ".\federation_bundle.exe" --delta . "'+$li+'" "'+$rd+'";exit $LASTEXITCODE')
 Download $rd 48MB
 Upload $ld
 $left=Get-Content -LiteralPath (Local $ld) -Raw|ConvertFrom-Json
 $right=Get-Content -LiteralPath (Local $rd) -Raw|ConvertFrom-Json
 $leftBytes=(Get-Item -LiteralPath (Local $ld)).Length
 $rightBytes=(Get-Item -LiteralPath (Local $rd)).Length
 InvokeLocal @('--import',$Root,(Local $rd))
 Remote ('& ".\federation_bundle.exe" --import . "'+$ld+'";exit $LASTEXITCODE')
 InvokeLocal @('--inventory',$Root,(Local $lf))
 Remote ('& ".\federation_bundle.exe" --inventory . "'+$rf+'";exit $LASTEXITCODE')
 Download $rf 2MB
 $a=[IO.File]::ReadAllText((Local $lf))
 $b=[IO.File]::ReadAllText((Local $rf))
 $v=$a|ConvertFrom-Json
 if($a -cne $b -or ($v.events -join ',') -cne ($v.all_events -join ',')){throw 'full verified inventories do not converge; inspect and repeat'}
 $report=@{ok=$true;events=@($v.all_events).Count;blobs=@($v.blobs).Count;left_delta_bytes=$leftBytes;right_delta_bytes=$rightBytes;left_delta_events=@($left.events).Count;right_delta_events=@($right.events).Count;last_success=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()}
 $report|ConvertTo-Json -Compress
}finally{
 foreach($name in $names){
   $p=Local $name
   if(Test-Path -LiteralPath $p){Remove-Item -LiteralPath $p -Force}
 }
 try{Remote ('foreach($p in @("'+($names -join '","')+'")){if(Test-Path -LiteralPath $p){Remove-Item -LiteralPath $p -Force}}')}catch{Write-Warning 'Remote staging cleanup deferred; no database was removed.'}
 $lock.Dispose()
}
