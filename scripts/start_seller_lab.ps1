param([ValidateRange(1,65535)][int]$Port=8788)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
$probe=New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback,$Port)
try{$probe.Start()}catch{throw "Port $Port is already in use; no existing process was changed."}finally{$probe.Stop()}
cargo build --locked --example seller_catalog
if($LASTEXITCODE -ne 0){throw 'Build failed'}
$run=Join-Path $root 'target\seller-lab-runtime'
New-Item -ItemType Directory -Force -Path $run | Out-Null
$id=[Guid]::NewGuid().ToString('N')
$exe=Join-Path $run "seller_catalog_$id.exe"
Copy-Item -LiteralPath (Join-Path $root 'target\debug\examples\seller_catalog.exe') -Destination $exe
$p=Start-Process -FilePath $exe -ArgumentList "$Port" -WorkingDirectory $root -WindowStyle Hidden -RedirectStandardOutput (Join-Path $run "$id.stdout.log") -RedirectStandardError (Join-Path $run "$id.stderr.log") -PassThru
$url="http://127.0.0.1:$Port/seller"
$ready=$false
for($i=0;$i -lt 30;$i++){
    if($p.HasExited){break}
    & curl.exe --noproxy '*' -f -sS -o NUL --connect-timeout 1 --max-time 2 $url 2>$null
    if($LASTEXITCODE -eq 0){$ready=$true;break}
    Start-Sleep -Milliseconds 250
}
if(!$ready){
    if(!$p.HasExited){Stop-Process -Id $p.Id}
    throw 'Seller lab failed HTTP readiness check; inspect runtime logs.'
}
Write-Output "PeopleMarket seller lab PID=$($p.Id) URL=$url"
