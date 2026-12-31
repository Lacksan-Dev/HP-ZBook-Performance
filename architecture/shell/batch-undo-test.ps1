# Child of copy-undo-test.ps1, sharing its disposable preview and key helpers.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
function Stage-Batch {
    Visit-Transfer $source 8
    $null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](7 -shl 16))
    Send-Transfer 0x301
    Wait-Status '8 ready to paste'
}
function Paste-Batch($dir){
    $null=[IO.Directory]::CreateDirectory($dir)
    Visit-Transfer $dir 0
    Send-Transfer 0x302
    Wait-Status '8 copied'
    Await-View Rust $dir 8
    if(!(Test-Bytes $dir)){throw 'Initial batch parity'}
}
function Next-Recovery {
    foreach($i in 1..128){
        $path=Join-Path $Fixture "Lacksan Undo $i"
        if(![IO.Directory]::Exists($path)){return $path}
    }
    throw 'Recovery slots exhausted'
}

Stage-Batch
$dir=Join-Path $Fixture 'BatchSafety'
Paste-Batch $dir
$last=Join-Path $dir 'item8.bin'
$recovery=Next-Recovery
$lock=[IO.File]::Open($last,'Open','Read','None')
try{
    Send-CopyHistory $undo
    Wait-Status 'Copy unavailable'
}finally{$lock.Dispose()}
if(!(Test-Bytes $dir) -or [IO.Directory]::Exists($recovery)){throw 'Locked member split batch'}
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 0
if(!(Test-Bytes $recovery)){throw 'Incomplete recovery'}
[IO.File]::WriteAllText($last,'occupied')
Await-View Rust $dir 1
Send-CopyHistory $redo
Wait-Status 'Name exists'
if(!(Test-Bytes $recovery) -or [IO.Directory]::GetFiles($dir).Length -ne 1 -or
   [IO.File]::ReadAllText($last) -cne 'occupied'){throw 'Redo collision split batch'}
[IO.File]::Move($last,(Join-Path $Fixture 'ReservedBatchName'))
Await-View Rust $dir 0
Send-CopyHistory $redo
Wait-Status 'Copy restored'
Await-View Rust $dir 8
Assert-Marked @($expected.Keys)
if(!(Test-Bytes $dir) -or [IO.Directory]::GetFiles($recovery).Length){throw 'Redo parity'}

# Keep the length and write time the same so the byte comparison must catch this.
$stamp=[IO.File]::GetLastWriteTimeUtc($last)
$changed=[IO.File]::ReadAllBytes($last)
$changed[200]=55
[IO.File]::WriteAllBytes($last,$changed)
[IO.File]::SetLastWriteTimeUtc($last,$stamp)
Send-CopyHistory $undo
Wait-Status 'Copy changed'
if([IO.Directory]::GetFiles($dir).Length -ne 8 -or [IO.Directory]::GetFiles($recovery).Length -or
   [IO.File]::ReadAllBytes($last)[200] -ne 55){throw 'Undo moved edited batch'}

# A skipped member prevents a partial history record.
$dir=Join-Path $Fixture 'BatchSkipped'
$null=[IO.Directory]::CreateDirectory($dir)
[IO.File]::Copy((Join-Path $source 'item8.bin'),(Join-Path $dir 'item8.bin'))
Visit-Transfer $dir 1
Send-Transfer 0x302
Answer-Conflict 7
Wait-Status '7 copied, 1 skipped'
Await-View Rust $dir 8
Send-CopyHistory $undo
Wait-Status 'Nothing to undo'
if(!(Test-Bytes $dir)){throw 'Partial paste became undoable'}
Write-Host 'BATCH PASS locked file, conflict, retry, multi-selection, edited member, partial paste'

# A held worker has all files pinned, before any directory or move. The UI
# must handle both Escape and a new visit before the harness releases it.
foreach($case in 'HeldRecovery','LeaveRecovery'){
    $id=if($case -eq 'HeldRecovery'){7}else{8}
    $dir=Join-Path $Fixture $case
    Paste-Batch $dir
    $unused=Next-Recovery
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Replay.Complete',[intptr]2)){throw 'Reset failed'}
    try{
        Send-CopyHistory $undo
        Wait-Probe $id
        Wait-Status 'Checking files'
        if($id -eq 7){
            Send-Key $lists.Rust 27
            Wait-Status 'Stopping recovery'
        }else{
            Visit-Transfer $source 8
            Assert-Address $source
        }
        if([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne $id){
            throw 'Recovery worker escaped hold before UI responded'
        }
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]$id)){throw 'Release failed'}
    }
    $limit=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Replay.Complete').ToInt32() -ne 1){
        if($limit.ElapsedMilliseconds -gt 5000){throw 'Recovery completion missing'}
        [Threading.Thread]::Sleep(1)
    }
    if(!(Test-Bytes $dir) -or [IO.Directory]::Exists($unused)){throw 'Cancellation moved files'}
    if($id -eq 7){
        Wait-Status 'Recovery cancelled'
        Send-CopyHistory $undo
        Wait-Status 'Copy undone'
        Await-View Rust $dir 0
        if(!(Test-Bytes $unused)){throw 'Retry after cancellation failed'}
    }else{
        Await-View Rust $source 8
        Assert-Address $source
        Send-CopyHistory $undo
        Wait-Status 'Nothing to undo'
        if(!(Test-Bytes $source)){throw 'Stale receipt changed another folder'}
    }
}
Write-Host 'RECOVERY PASS Escape and navigation processed under hold, no moves, retry, stale result suppressed'
$phases=@('Dispatch','Verify','Prepare','Move','Delivery')

# Both sides receive an identical paste. Prepare the COM source collection outside
# timing. Both timers include directory creation and a full check of original bytes.
$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "UndoBatch-$side-$trial"
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Paste-Batch $dir
            $recovery=Next-Recovery
            if($side -eq 'ShellCOM'){
                $items=$shell.NameSpace($dir).Items()
                if($items.Count -ne 8){throw 'Reference batch count'}
            }
            if($side -eq 'Rust'){
                foreach($phase in $phases){
                    if(![Nav]::SetProp($frames.Rust,"Lacksan.Replay.$phase",[intptr]2147483647)){throw 'Timing reset failed'}
                }
            }
            $timer.Start()
            if($side -eq 'Rust'){
                Send-CopyHistory $undo
            }else{
                $null=[IO.Directory]::CreateDirectory($recovery)
                $shell.NameSpace($recovery).MoveHere($items,0x414)
            }
            while($true){
                if([IO.Directory]::GetFiles($dir).Length -eq 0 -and [IO.Directory]::Exists($recovery) -and
                   (Test-Bytes $recovery) -and (Test-Bytes $source)){break}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Batch recovery timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){
                Wait-Status 'Copy undone'
                foreach($phase in $phases){
                    $raw=[Nav]::GetProp($frames.Rust,"Lacksan.Replay.$phase").ToInt64()
                    if($raw -le 0 -or $raw -eq 2147483647){throw "Missing recovery phase $phase"}
                    $Rows.Add([pscustomobject]@{operation="Replay$phase";variant=$side;trial=$trial;ms=(($raw-1)/1000.0);status='ok'})
                }
            }
            Await-View Rust $dir 0
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoBatch';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'UndoBatch' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete batch undo pairs'}
    Write-Host "BATCH $side 8x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

foreach($phase in $phases){
    $a=@($Rows|Where-Object {$_.operation -eq "Replay$phase" -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw "Incomplete phase $phase"}
    Write-Host "RECOVERY $phase n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

& "$PSScriptRoot/tree-undo-test.ps1" -Fixture $Fixture -Rows $Rows
& "$PSScriptRoot/mixed-undo-test.ps1" -Fixture $Fixture -Rows $Rows
& "$PSScriptRoot/history-undo-test.ps1" -Fixture $Fixture -Rows $Rows
