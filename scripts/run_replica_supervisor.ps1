param(
    [Parameter(Mandatory=$true)][string]$Source,
    [Parameter(Mandatory=$true)][string]$Root,
    [Parameter(Mandatory=$true)][string]$Python,
    [ValidateRange(1,65535)][int]$Port=8790
)
$ErrorActionPreference='Stop'
$Root=(Resolve-Path -LiteralPath $Root).Path
$exe=Join-Path $Root 'replica_catalog.r3b.exe'
if(!(Test-Path -LiteralPath $exe)){throw 'replica executable missing'}
$sync=Join-Path $PSScriptRoot 'sync_replica.py'
if(!(Test-Path -LiteralPath $sync)){throw 'sync script missing'}
$listener=Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
if($listener){
    $p=Get-Process -Id $listener.OwningProcess -ErrorAction Stop
    if($p.Path -ne $exe){throw 'port owned by another process; no action taken'}
}else{
    $p=Start-Process -FilePath $exe -ArgumentList @('--serve',('"'+$Root+'"'),"$Port") -WorkingDirectory $Root -WindowStyle Hidden -RedirectStandardOutput (Join-Path $Root 'replica-r3b.stdout.log') -RedirectStandardError (Join-Path $Root 'replica-r3b.stderr.log') -PassThru
}
$ready=$false
for($i=0;$i -lt 25;$i++){
    if($p.HasExited){break}
    $h=& curl.exe --noproxy '*' -s --max-time 2 "http://127.0.0.1:$Port/healthz" 2>$null
    if($LASTEXITCODE -eq 0){
        try{$v=$h|ConvertFrom-Json;if($v.generation -match '^[a-f0-9]{32}$'){$ready=$true;break}}catch{}
    }
    Start-Sleep -Milliseconds 400
}
if(!$ready){throw 'replica health check failed'}
$log=Join-Path $Root 'last-sync.log'
$old=$ErrorActionPreference
$ErrorActionPreference='Continue'
try{
    & $Python -X utf8 $sync $Source $Root $exe --replica-port $Port *> $log
    $code=$LASTEXITCODE
}finally{$ErrorActionPreference=$old}
if($code -ne 0){throw "sync failed; previous read-only generation retained; inspect last-sync.log (exit $code)"}
Write-Output 'REPLICA_SUPERVISOR_OK'
