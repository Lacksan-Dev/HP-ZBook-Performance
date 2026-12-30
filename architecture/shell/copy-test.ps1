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
function Test-Tree($dir){
    if(![IO.Directory]::Exists([IO.Path]::Combine($dir,'Bundle'))){return $false}
    try{
        $entries=[IO.Directory]::GetFileSystemEntries($dir,'*',[IO.SearchOption]::AllDirectories)
        if($entries.Length -ne ($treeFolders.Count+$treeData.Count)){return $false}
        foreach($child in $treeFolders){
            if(![IO.Directory]::Exists([IO.Path]::Combine($dir,$child))){return $false}
        }
        foreach($name in $treeData.Keys){
            $bytes=[IO.File]::ReadAllBytes([IO.Path]::Combine($dir,$name))
            if([Convert]::ToBase64String($bytes) -cne $treeData[$name]){return $false}
        }
    }catch [IO.IOException]{return $false}
    return $true
}
function Test-PartialTree {
    $parent=Join-Path $fixture 'Interrupted'
    $nested=Join-Path $parent 'Pending\child'
    $output=Join-Path $fixture 'Rollback'
    $null=[IO.Directory]::CreateDirectory($nested)
    $null=[IO.Directory]::CreateDirectory($output)
    [IO.File]::WriteAllText((Join-Path $nested 'HeldLeaf.bin'),'partial')
    Visit-Transfer $parent 1
    [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
    Send-Transfer 0x301
    Wait-Status '1 ready to paste'
    Visit-Transfer $output 0
    Send-Transfer 0x302
    Wait-Probe 6
    if([IO.Directory]::Exists((Join-Path $output 'Pending')) -or
        [IO.Directory]::GetFiles($output,'HeldLeaf.bin',[IO.SearchOption]::AllDirectories).Length -ne 1){
        throw 'Unexpected visibility of staged folder'
    }
    Send-Key $lists.Rust 27
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]6)){throw 'Tree release failed'}
    Wait-Status 'Stopped, 0 copied'
    Await-View Rust $output 0
    if([IO.Directory]::GetFileSystemEntries($output).Length){throw 'Tree rollback left partial entries'}
    if([IO.File]::ReadAllText((Join-Path $nested 'HeldLeaf.bin')) -cne 'partial'){throw 'Cancel changed source'}
    Write-Host 'TREE PASS cancel after a staged leaf, rollback, source retained'
}
function Measure-Copy($kind,$prepared,$count){
    $shell=New-Object -ComObject Shell.Application
    $items=$shell.NameSpace($prepared).Items()
    if($items.Count -ne $count){throw 'Copy reference source mismatch'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $dest=Join-Path $fixture "$kind-$side-$trial"
            $null=[IO.Directory]::CreateDirectory($dest)
            # Keep a live preview watching the destination on both sides.
            Visit-Transfer $dest 0
            $folder=$shell.NameSpace($dest)
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try{
                if($side -eq 'Rust'){Send-Transfer 0x302}
                else{$folder.CopyHere($items,0x414)}
                while($true){
                    if($kind -eq 'CopyTree'){
                        if(Test-Tree $dest){break}
                    }elseif(Test-Bytes $dest){break}
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Copy parity timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $timer.Stop()
                if($side -eq 'Rust'){Wait-Status "$count copied"}
                Await-View Rust $dest $count
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation=$kind;variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $kind -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete copy pairs'}
        Write-Host "COPY $kind $side byte parity 8x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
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

    Measure-Copy 'CopyBytes' $source 8
    Test-PartialTree

    $treeInput=Join-Path $fixture 'TreeInput'
    $treeFolders=@('Bundle','Bundle\First','Bundle\Second','Bundle\Second\Deep','Bundle\Second\Empty')
    foreach($child in $treeFolders){$null=[IO.Directory]::CreateDirectory((Join-Path $treeInput $child))}
    $treeData=@{}
    foreach($i in 1..8){
        $name="item$i.bin"
        $relative=if($i -le 4){"Bundle\First\$name"}else{"Bundle\Second\Deep\$name"}
        [IO.File]::Copy((Join-Path $source $name),(Join-Path $treeInput $relative))
        $treeData[$relative]=$expected[$name]
    }
    Visit-Transfer $treeInput 1
    [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
    Send-Transfer 0x301
    Wait-Status '1 ready to paste'
    Visit-Transfer (Join-Path $treeInput 'Bundle\First') 4
    Send-Transfer 0x302
    Wait-Status '0 copied, 1 failed'
    if(!(Test-Tree $treeInput)){throw 'Descendant paste altered source'}
    Measure-Copy 'CopyTree' $treeInput 1
    # Last pair ends with a populated target. Retrying must skip the whole tree.
    Send-Transfer 0x302
    Wait-Status '0 copied, 1 skipped'
    if(!(Test-Tree $treeInput)){throw 'Source tree changed'}
    Write-Host 'TREE PASS descendant refusal, nested byte parity, empty folder, conflict skip'
}finally{Close-Host $app}
