param(
 [Parameter(Mandatory=$true)][string]$Root,
 [Parameter(Mandatory=$true)][string]$Peer,
 [Parameter(Mandatory=$true)][string]$RemoteComputer,
 [Parameter(Mandatory=$true)][string]$RemoteRoot,
 [Parameter(Mandatory=$true)][string]$IdentityFile
)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
if($Peer -notmatch '^[A-Za-z0-9._-]+@100\.[0-9]+\.[0-9]+\.[0-9]+$' -or $RemoteComputer -notmatch '^[A-Za-z0-9-]+$' -or $RemoteRoot -notmatch '^[A-Z]:/[A-Za-z0-9_/-]+$' -or $RemoteRoot -match '\.\.|//'){throw 'expected explicit private peer and dedicated lab root'}
$Root=(Resolve-Path -LiteralPath $Root).Path
$exe=Join-Path $Root 'federation_bundle.exe'
if(!(Test-Path -LiteralPath $exe) -or !(Test-Path -LiteralPath (Join-Path $Root 'federation-authors.json')) -or !(Test-Path -LiteralPath $IdentityFile)){throw 'lab configuration missing'}
$common=@('-i',$IdentityFile,'-o','IdentitiesOnly=yes','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes','-o','ConnectTimeout=10','-o','ServerAliveInterval=10','-o','ServerAliveCountMax=2')
$lock=[IO.File]::Open((Join-Path $Root 'exchange.lock'),[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
$id=[Guid]::NewGuid().ToString('N')
$localOut=Join-Path $Root ("out-$id.json")
$localIn=Join-Path $Root ("in-$id.json")
$remoteOut="out-$id.json"
$remoteIn="in-$id.json"
$remotePrefix='$ErrorActionPreference="Stop";$ProgressPreference="SilentlyContinue";if($env:COMPUTERNAME -ne "'+$RemoteComputer+'"){throw "wrong host"};Set-Location -LiteralPath "'+$RemoteRoot+'";'
function Remote([string]$body){
 $payload=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($remotePrefix+$body))
 & ssh @common $Peer "powershell -NoProfile -NonInteractive -EncodedCommand $payload"
 if($LASTEXITCODE){throw "remote exchange failed: $LASTEXITCODE"}
}
try{
 & $exe --export $Root $localOut
 if($LASTEXITCODE){throw 'local export failed'}
 Remote ('& ".\federation_bundle.exe" --export . "'+$remoteOut+'";if($LASTEXITCODE){exit $LASTEXITCODE};if((Get-Item -LiteralPath "'+$remoteOut+'").Length -gt 48MB){throw "size limit"}')
 & scp @common ($Peer+':'+$RemoteRoot+'/'+$remoteOut) $localIn
 if($LASTEXITCODE -or (Get-Item -LiteralPath $localIn).Length -gt 48MB){throw 'download failed'}
 & scp @common $localOut ($Peer+':'+$RemoteRoot+'/'+$remoteIn)
 if($LASTEXITCODE){throw 'upload failed'}
 # Verify on each receiver. A failed transfer cannot delete any catalog entries.
 & $exe --import $Root $localIn
 if($LASTEXITCODE){throw 'local import failed'}
 Remote ('& ".\federation_bundle.exe" --import . "'+$remoteIn+'";exit $LASTEXITCODE')
 $a=& $exe --status $Root
 if($LASTEXITCODE){throw 'local status failed'}
 $b=Remote ('& ".\federation_bundle.exe" --status .;exit $LASTEXITCODE')
 $x=$a|ConvertFrom-Json;$y=$b|ConvertFrom-Json
 if($x.events -ne $y.events -or $x.blobs -ne $y.blobs -or ($x.active -join ',') -ne ($y.active -join ',')){throw 'peer views not yet converged; next exchange retries'}
 $state=@{ok=$true;last_success=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds();events=$x.events;active=@($x.active).Count;blobs=$x.blobs}|ConvertTo-Json -Compress
 $temp=Join-Path $Root ("status-$id.tmp")
 [IO.File]::WriteAllText($temp,$state,(New-Object System.Text.UTF8Encoding($false)))
 Move-Item -LiteralPath $temp -Destination (Join-Path $Root 'exchange-status.json') -Force
 Write-Output "R3D_EXCHANGE_OK $state"
}finally{
 foreach($p in @($localOut,$localIn)){if(Test-Path -LiteralPath $p){Remove-Item -LiteralPath $p -Force}}
 try{Remote ('foreach($p in @("'+$remoteIn+'","'+$remoteOut+'")){if(Test-Path -LiteralPath $p){Remove-Item -LiteralPath $p -Force}}')}catch{Write-Warning 'Remote staging cleanup deferred; no database was removed.'}
 $lock.Dispose()
}
