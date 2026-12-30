# Hosted Windows fixture. Both sides start with the same prepared eight items.
param($Root,$Rows)
$ErrorActionPreference='Stop'
$fixture=Join-Path $Root 'Transfer'
$source=Join-Path $fixture 'Input'
$held=Join-Path $fixture 'HeldCopy'
$conflict=Join-Path $fixture 'Existing'
foreach($dir in $source,$held,$conflict){$null=[IO.Directory]::CreateDirectory($dir)}
$expected=@{}
foreach($i in 1..8){
    $name="item$i.bin"
    $data=New-Object byte[] 4096
    $data[0]=$i
    $data[4095]=255-$i
    [IO.File]::WriteAllBytes((Join-Path $source $name),$data)
    $expected[$name]=[Convert]::ToBase64String($data)
}
function Send-Transfer([int]$message){
    if(![Nav]::PostMessage($lists.Rust,$message,[intptr]::Zero,[intptr]::Zero)){throw 'Transfer delivery failed'}
}
function Visit-Transfer($dir,$count){
    Set-AddressText $dir
    Send-Key $address 13
    Await-View Rust $dir $count
}
function Test-Bytes($dir){
    if([IO.Directory]::GetFiles($dir).Length -ne 8){return $false}
    foreach($name in $expected.Keys){
        try{$bytes=[IO.File]::ReadAllBytes([IO.Path]::Combine($dir,$name))}
        catch [IO.IOException]{return $false}
        if([Convert]::ToBase64String($bytes) -cne $expected[$name]){return $false}
    }
    return $true
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'"') -PassThru
try{
    $apps=@{Rust=$app}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 10
        $app.Refresh()
        if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Copy preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=(Await-Control $frames.Rust 15)}
    $address=Await-Control $frames.Rust 12
    Await-View Rust $fixture 3
    Visit-Transfer $source 8
    $null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](7 -shl 16))
    Send-Transfer 0x301
    Wait-Status '8 ready to paste'

    # Hold only the probe worker before the first write. Escape must still work.
    Visit-Transfer $held 0
    Send-Transfer 0x302
    Wait-Probe 5
    Send-Key $lists.Rust 27
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Copy release failed'}
    Wait-Status 'Stopped, 0 copied'
    if([IO.Directory]::GetFiles($held).Length){throw 'Cancelled copy wrote files'}

    $keep=Join-Path $conflict 'item1.bin'
    [IO.File]::WriteAllText($keep,'retain')
    Visit-Transfer $conflict 1
    Send-Transfer 0x302
    Wait-Status '7 copied, 1 skipped'
    Await-View Rust $conflict 8
    if([IO.File]::ReadAllText($keep) -cne 'retain'){throw 'Conflict changed target'}
    Send-Transfer 0x302
    Wait-Status '0 copied, 8 skipped'
    Write-Host 'COPY PASS cancel before write, retain conflict, refresh listing and retry'

    $shell=New-Object -ComObject Shell.Application
    $items=$shell.NameSpace($source).Items()
    if($items.Count -ne 8){throw 'Copy reference source mismatch'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $dest=Join-Path $fixture "$side-$trial"
            $null=[IO.Directory]::CreateDirectory($dest)
            # Keep a live preview watching the destination on both sides.
            Visit-Transfer $dest 0
            $folder=$shell.NameSpace($dest)
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try{
                if($side -eq 'Rust'){Send-Transfer 0x302}
                else{$folder.CopyHere($items,0x414)}
                while(!(Test-Bytes $dest)){
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Copy parity timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $timer.Stop()
                if($side -eq 'Rust'){Wait-Status '8 copied'}
                Await-View Rust $dest 8
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation='CopyBytes';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq 'CopyBytes' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete copy pairs'}
        Write-Host "COPY $side byte parity 8x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}finally{Close-Host $app}
