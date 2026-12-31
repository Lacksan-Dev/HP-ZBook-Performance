# Same probe, shelf and keyboard helpers as the other hosted rename tests.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'

function Set-RefreshPolicy([int]$policy){
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Edit.Refresh',[intptr]$policy) -or
       ![Nav]::SetProp($frames.Rust,'Lacksan.Edit.ViewMode',[intptr]3) -or
       ![Nav]::SetProp($frames.Rust,'Lacksan.Edit.ViewUs',[intptr](-1))){
        throw 'Refresh probe setup failed'
    }
}
function Read-Refresh([int]$policy){
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        $mode=[Nav]::GetProp($frames.Rust,'Lacksan.Edit.ViewMode').ToInt32()
        if($mode -ne 3){break}
        if($limit.ElapsedMilliseconds -gt 3000){throw 'Missing refresh measurement'}
        [Threading.Thread]::Sleep(1)
    }while($true)
    $raw=[Nav]::GetProp($frames.Rust,'Lacksan.Edit.ViewUs').ToInt64()
    if($mode -ne $policy -or $raw -lt 1){throw "Refresh expected $policy observed $mode ($raw)"}
    return ($raw-1)/1000.0
}
function Assert-Order($present,$absent,[int]$index){
    $list=$lists.Rust
    if([Nav]::SendMessage($list,0x1a2,[intptr](-1),$present).ToInt32() -ne $index -or
       [Nav]::SendMessage($list,0x1a2,[intptr](-1),$absent).ToInt32() -ne -1 -or
       [Nav]::List($list,0x19f,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne $index -or
       [Nav]::List($list,0x19d,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne $index){
        throw "Wrong row, caret or anchor for $present"
    }
    Assert-Selection $present
}

# Hold the watcher after its initial read. A committed move must appear before
# release, then survive a separate addition that shifts its sorted position.
$dir=Join-Path $Fixture 'RefreshRace'
$null=[IO.Directory]::CreateDirectory($dir)
[IO.File]::WriteAllText((Join-Path $dir 'Alpha'),'payload')
[IO.File]::WriteAllText((Join-Path $dir 'Middle'),'unchanged')
Set-RefreshPolicy 2
try{
    Visit-Transfer $dir 2
    Wait-Probe 15
    Start-RenameEdit 'Alpha'
    Set-AddressText 'Zulu'
    Send-Key $address 13
    Wait-Renamed $dir 'Zulu' 2 $true
    $null=Read-Refresh 2
    Assert-Order 'Zulu' 'Alpha' 1
    [IO.File]::WriteAllText((Join-Path $dir 'Beta'),'external')
    if([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne 15){
        throw 'Rename waited for the stale scan'
    }
}finally{
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]15)){throw 'Release failed'}
}
Wait-Renamed $dir 'Zulu' 3 $true
Assert-Order 'Zulu' 'Alpha' 2
Send-HistoryKey $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Alpha' 3 $true
Assert-Order 'Alpha' 'Zulu' 0
Send-HistoryKey $redo
Wait-Status 'Rename redone'
Wait-Renamed $dir 'Zulu' 3 $true
Assert-Order 'Zulu' 'Alpha' 2
if([IO.File]::ReadAllText((Join-Path $dir 'Beta')) -cne 'external' -or
   [IO.File]::ReadAllText((Join-Path $dir 'Zulu')) -cne 'payload'){throw 'Concurrent file parity failed'}
Write-Host 'REFRESH PASS stale scan, external insertion, sorted selection, caret, anchor, undo and redo'

# Keep the worker and folder fixed. Alternate a forced reload and the direct
# row change. Restore the exact precondition outside each measurement.
$dir=Join-Path $Fixture 'RefreshPairs'
$null=[IO.Directory]::CreateDirectory($dir)
$old=Join-Path $dir 'Alpha'
$next=Join-Path $dir 'Zulu'
[IO.File]::WriteAllText($old,'payload')
foreach($i in 1..255){[IO.File]::WriteAllText((Join-Path $dir "Middle-$i"),"fixed-$i")}
Visit-Transfer $dir 256
foreach($trial in 0..20){
    $order=if($trial%2){'Row','Reload'}else{'Reload','Row'}
    foreach($side in $order){
        $policy=if($side -eq 'Reload'){1}else{2}
        $status='failed'
        $viewMs=$null
        $timer=[Diagnostics.Stopwatch]::new()
        try{
            # Let the previous undo's watcher settle outside the measured interval.
            [Threading.Thread]::Sleep(60)
            Start-RenameEdit 'Alpha'
            Set-AddressText 'Zulu'
            Set-RefreshPolicy $policy
            $timer.Start()
            Send-Key $address 13
            Wait-Renamed $dir 'Zulu' 256 $true
            $timer.Stop()
            $viewMs=Read-Refresh $policy
            Assert-Order 'Zulu' 'Alpha' 255
            if([IO.File]::Exists($old) -or [IO.File]::ReadAllText($next) -cne 'payload'){
                throw 'Rename parity failed'
            }
            Set-RefreshPolicy 2
            Send-HistoryKey $undo
            Wait-Status 'Rename undone'
            Wait-Renamed $dir 'Alpha' 256 $true
            Assert-Order 'Alpha' 'Zulu' 0
            if([IO.File]::Exists($next) -or [IO.File]::ReadAllText($old) -cne 'payload'){
                throw 'Reset parity failed'
            }
            $status='ok'
        }finally{
            $timer.Stop()
            $Rows.Add([pscustomobject]@{operation='RenameReady';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            $Rows.Add([pscustomobject]@{operation='RenameView';variant=$side;trial=$trial;ms=$viewMs;status=$status})
        }
    }
}
foreach($i in 1..255){
    if([IO.File]::ReadAllText((Join-Path $dir "Middle-$i")) -cne "fixed-$i"){throw 'Neighbor changed'}
}
foreach($metric in 'RenameReady','RenameView'){
    foreach($side in 'Reload','Row'){
        $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw "Incomplete $metric $side"}
        Write-Host "REFRESH $metric $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
}
& "$PSScriptRoot/virtual-rename-test.ps1" -Fixture $Fixture -Rows $Rows
& "$PSScriptRoot/grid-rename-test.ps1" -Fixture $Fixture -Rows $Rows
