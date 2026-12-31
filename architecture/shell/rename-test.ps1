# Invoked only from the hosted copy lab, sharing its preview and navigation helpers.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
$dir=Join-Path $Fixture 'Edit'
$nested=Join-Path $dir 'Folder.v1'
$null=[IO.Directory]::CreateDirectory($nested)
[IO.File]::WriteAllText((Join-Path $nested 'leaf'),'nested')
$old=Join-Path $dir 'sample.txt'
[IO.File]::WriteAllText($old,'original')
[IO.File]::WriteAllText((Join-Path $dir 'taken.txt'),'reserved')
Visit-Transfer $dir 3
$null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](1 -shl 16))
Send-Key $lists.Rust 0x71
Wait-Status 'Select one item'
Assert-Address $dir
Start-RenameEdit 'sample.txt'
if([Nav]::List($address,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne (6 -shl 16)){
    throw 'File stem selection'
}
Set-AddressText '..\escape'
Send-Key $address 13
Wait-Status 'Invalid name'
Set-AddressText 'taken.txt'
Send-Key $address 13
Wait-Status 'Name exists'
Send-Key $address 27
Wait-Status '3 items'
Assert-Address $dir
if([IO.File]::ReadAllText($old) -cne 'original' -or
   [IO.File]::ReadAllText((Join-Path $dir 'taken.txt')) -cne 'reserved'){throw 'Cancel or collision changed bytes'}

Start-RenameEdit 'sample.txt'
$unicode=([char]0x6771).ToString()+[char]0x4eac+'.txt'
Set-AddressText $unicode
[IO.File]::WriteAllText((Join-Path $dir 'AAA'),'inserted')
Await-View Rust $dir 4
Assert-Address $unicode
Send-Key $address 13
Wait-Renamed $dir $unicode 4 $true
$renamed=Join-Path $dir $unicode
if([IO.File]::Exists($old) -or [IO.File]::ReadAllText($renamed) -cne 'original'){throw 'Unicode rename changed bytes'}

Start-RenameEdit $unicode
Set-AddressText 'unexpected'
[IO.File]::Move($renamed,$old)
[IO.File]::WriteAllText($renamed,'replacement')
Send-Key $address 13
Wait-Status 'Source changed'
Send-Key $address 27
Wait-Status '5 items'
Await-View Rust $dir 5
if([IO.File]::ReadAllText($renamed) -cne 'replacement' -or
   [IO.File]::ReadAllText($old) -cne 'original'){throw 'Stale edit changed files'}

Start-RenameEdit 'Folder.v1'
if([Nav]::List($address,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne (9 -shl 16)){
    throw 'Directory selection'
}
Set-AddressText 'Archive.v2'
Send-Key $address 13
Wait-Renamed $dir 'Archive.v2' 5 $true
if([IO.Directory]::Exists($nested) -or
   [IO.File]::ReadAllText((Join-Path $dir 'Archive.v2\leaf')) -cne 'nested'){throw 'Directory rename parity'}
Write-Host 'RENAME PASS selection, cancel, traversal, collision, Unicode, live update, replacement and folder'

# Only the load probe accepts this frame-local Ctrl shortcut simulation.
function Send-HistoryKey([int]$key,[intptr]$target=$lists.Rust){
    if(![Nav]::PostMessage($target,0x8085,[intptr]$key,[intptr]1)){throw 'History delivery failed'}
}
$undo=0x5a
$redo=0x59
$archive=Join-Path $dir 'Archive.v2'
# Another row is selected and the previous name is occupied. Leave both intact.
[Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'AAA'))
[IO.File]::WriteAllText($nested,'reserved')
Await-View Rust $dir 6
Send-HistoryKey $undo
Wait-Status 'Name exists'
if([IO.File]::ReadAllText($nested) -cne 'reserved' -or
   [IO.File]::ReadAllText((Join-Path $archive 'leaf')) -cne 'nested'){throw 'Undo collision changed data'}
[IO.File]::Move($nested,(Join-Path $dir 'reserved'))
Send-HistoryKey $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Folder.v1' 6 $true
if([IO.File]::ReadAllText((Join-Path $nested 'leaf')) -cne 'nested'){throw 'Undo lost child'}
Send-HistoryKey $redo
Wait-Status 'Rename redone'
Wait-Renamed $dir 'Archive.v2' 6 $true

# Replace the directory with another directory at exactly the same path.
$heldFolder=Join-Path $dir 'held'
[IO.Directory]::Move($archive,$heldFolder)
$null=[IO.Directory]::CreateDirectory($archive)
[IO.File]::WriteAllText((Join-Path $archive 'leaf'),'other')
Await-View Rust $dir 7
Send-HistoryKey $undo
Wait-Status 'Source changed'
if([IO.Directory]::Exists($nested) -or [IO.File]::ReadAllText((Join-Path $archive 'leaf')) -cne 'other' -or
    [IO.File]::ReadAllText((Join-Path $heldFolder 'leaf')) -cne 'nested'){throw 'Undo renamed a replacement'}
[IO.Directory]::Move($archive,(Join-Path $dir 'other'))
[IO.Directory]::Move($heldFolder,$archive)
Send-HistoryKey $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Folder.v1' 7 $true
Start-RenameEdit 'Folder.v1'
Set-AddressText 'Branch'
Send-Key $address 13
Wait-Renamed $dir 'Branch' 7 $true
Send-HistoryKey $redo
Wait-Status 'Nothing to redo'
Assert-Selection 'Branch'
Visit-Transfer (Join-Path $dir 'Branch') 1
Send-HistoryKey $undo
Wait-Status 'Nothing to undo'
if([IO.File]::ReadAllText((Join-Path $dir 'Branch\leaf')) -cne 'nested'){throw 'Branch lost child'}
Write-Host 'UNDO PASS collision retry, folder identity, replacement refusal, reselection, redo and scope'

# Stop after opening and identifying the source, before final path validation.
# All UI and filesystem checks below must finish before the worker can proceed.
foreach($case in 'HeldRename','LeaveRename','ReplaceRename'){
    $id=switch($case){
        'HeldRename' {10}
        'LeaveRename' {11}
        'ReplaceRename' {12}
    }
    $dir=Join-Path $Fixture $case
    $null=[IO.Directory]::CreateDirectory($dir)
    $old=Join-Path $dir 'Alpha'
    $next=Join-Path $dir 'Zulu'
    $held=Join-Path $dir 'Parked'
    [IO.File]::WriteAllText($old,'original')
    Visit-Transfer $dir 1
    Start-RenameEdit 'Alpha'
    Set-AddressText 'Zulu'
    Send-Key $address 13
    Wait-Renamed $dir 'Zulu' 1 $true
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Replay.Complete',[intptr]2)){throw 'Reset failed'}
    try{
        Send-HistoryKey $undo
        Wait-Probe $id
        Wait-Status 'Checking files'
        switch($id){
            10 {
                Send-Key $lists.Rust 27
                Wait-Status 'Stopping recovery'
            }
            11 {
                Visit-Transfer $source 8
                Assert-Address $source
            }
            12 {
                [IO.File]::Move($next,$held)
                [IO.File]::WriteAllText($next,'replacement')
                Await-View Rust $dir 2
            }
        }
        if([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne $id){
            throw "UI response missed rename hold $case"
        }
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]$id)){throw 'Release failed'}
    }
    $limit=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Replay.Complete').ToInt32() -ne 1){
        if($limit.ElapsedMilliseconds -gt 5000){throw "Missing rename completion $case"}
        [Threading.Thread]::Sleep(1)
    }
    if([IO.File]::Exists($old)){throw "Unexpected rename $case"}
    if($id -eq 12){
        Wait-Status 'Source changed'
        if([IO.File]::ReadAllText($held) -cne 'original' -or
           [IO.File]::ReadAllText($next) -cne 'replacement'){throw 'Replacement changed'}
        continue
    }
    if([IO.File]::ReadAllText($next) -cne 'original'){throw 'Cancelled undo changed data'}
    if($id -eq 10){
        Wait-Status 'Recovery cancelled'
        Send-HistoryKey $undo
        Wait-Status 'Rename undone'
        Wait-Renamed $dir 'Alpha' 1 $true
        if([IO.File]::ReadAllText($old) -cne 'original'){throw 'Retry lost data'}
        Send-HistoryKey $redo
        Wait-Status 'Rename redone'
        Wait-Renamed $dir 'Zulu' 1 $true
    }else{
        Await-View Rust $source 8
        Assert-Address $source
        Send-HistoryKey $undo
        Wait-Status 'Nothing to undo'
        if(!(Test-Bytes $source)){throw 'Stale history changed input'}
    }
}
Write-Host 'RENAME PASS Escape, retry, redo, navigation and same-path replacement during worker hold'

# The probe can pause opening a handle or applying a submitted name.
function Arm-Edit {
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Edit.Complete',[intptr]2) -or
       ![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]99)){
        throw 'Edit gate reset failed'
    }
}
function Finish-Edit([int]$id){
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]$id)){throw 'Edit release failed'}
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Edit.Complete').ToInt32() -ne 1){
        if($clock.ElapsedMilliseconds -gt 5000){throw 'Missing edit completion'}
        [Threading.Thread]::Sleep(1)
    }
}
$dir=Join-Path $Fixture 'EditDelay'
$null=[IO.Directory]::CreateDirectory($dir)
$old=Join-Path $dir 'DelayApply'
$other=Join-Path $dir 'DelayOpen'
$next=Join-Path $dir 'Submitted'
[IO.File]::WriteAllText($old,'original')
[IO.File]::WriteAllText($other,'untouched')
Visit-Transfer $dir 2
[Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'DelayOpen'))
Arm-Edit
try{
    Send-Key $lists.Rust 0x71
    Wait-Probe 13
    Wait-Status 'Checking rename'
    Visit-Transfer $source 8
    Assert-Address $source
    if([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne 13){throw 'Late navigation'}
}finally{Finish-Edit 13}
Await-View Rust $source 8
Assert-Address $source
Visit-Transfer $dir 2

# Same frame and draft text. Time from posted Escape until the folder path
# returns. Hold setup, completion and byte verification are outside timing.
foreach($trial in 0..10){
    $order=if($trial%2){'Idle','Held'}else{'Held','Idle'}
    foreach($side in $order){
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        $heldEdit=$side -eq 'Held'
        Start-RenameEdit 'DelayApply'
        Set-AddressText 'Submitted'
        $buf=[Text.StringBuilder]::new(32768)
        try{
            try{
                if($heldEdit){
                    Arm-Edit
                    Send-Key $address 13
                    Wait-Probe 14
                    Wait-Status 'Checking rename'
                }
                Assert-Address 'Submitted'
                $timer.Start()
                Send-Key $address 27
                do{
                    $null=[Nav]::ReadText($address,13,[intptr]$buf.Capacity,$buf)
                    if($buf.ToString() -ceq $dir){break}
                    if($timer.ElapsedMilliseconds -gt 3000){$status='timeout';throw 'Escape timed out'}
                    [Threading.Thread]::Sleep(1)
                }while($true)
                $timer.Stop()
                if($heldEdit -and [Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne 14){
                    throw 'Escape missed the hold'
                }
            }finally{if($heldEdit){Finish-Edit 14}}
            if([IO.File]::Exists($next) -or [IO.File]::ReadAllText($old) -cne 'original' -or
               [IO.File]::ReadAllText($other) -cne 'untouched'){throw 'Escape changed the files'}
            Send-HistoryKey $undo
            Wait-Status 'Nothing to undo'
            Assert-Address $dir
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='F2Escape';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Idle','Held'){
    $a=@($Rows|Where-Object {$_.operation -eq 'F2Escape' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete Escape trials'}
    Write-Host "F2 Escape $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

# Replace the path after Enter. The pinned handle must fail the final check.
Start-RenameEdit 'DelayApply'
Set-AddressText 'Submitted'
Arm-Edit
$park=Join-Path $dir 'Original'
try{
    Send-Key $address 13
    Wait-Probe 14
    [IO.File]::Move($old,$park)
    [IO.File]::WriteAllText($old,'replacement')
    Await-View Rust $dir 3
}finally{Finish-Edit 14}
Wait-Status 'Source changed'
Send-Key $address 27
Wait-Status '3 items'
if([IO.File]::Exists($next) -or [IO.File]::ReadAllText($old) -cne 'replacement' -or
   [IO.File]::ReadAllText($park) -cne 'original'){throw 'F2 moved a replacement'}
Write-Host 'F2 PASS navigation during open, Escape before move, unchanged history and replacement after Enter'

# Alternate order, prepare both sides before timing, observe identical on-disk results.
$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "Rename-$side-$trial"
        $null=[IO.Directory]::CreateDirectory($dir)
        $old=Join-Path $dir 'Alpha'
        $next=Join-Path $dir 'Zulu'
        $other=Join-Path $dir 'Middle'
        [IO.File]::WriteAllText($old,'payload')
        [IO.File]::WriteAllText($other,'unchanged')
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Visit-Transfer $dir 2
            if($side -eq 'Rust'){
                Start-RenameEdit 'Alpha'
                Set-AddressText 'Zulu'
            }else{
                $folder=$shell.NameSpace($dir)
                $item=$folder.ParseName('Alpha')
                if(!$item){throw 'Missing Shell item'}
            }
            $timer.Start()
            if($side -eq 'Rust'){Send-Key $address 13}else{$item.Name='Zulu'}
            while($true){
                try{
                    if(![IO.File]::Exists($old) -and [IO.File]::ReadAllText($next) -ceq 'payload' -and
                       [IO.File]::ReadAllText($other) -ceq 'unchanged'){break}
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Rename timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            Wait-Renamed $dir 'Zulu' 2 ($side -eq 'Rust')
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='RenameFile';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
        # Reverse the same successful rename. The Shell reference uses a
        # prepared inverse operation, independent of Explorer's global undo.
        $timer.Reset()
        $status='failed'
        try{
            if($side -eq 'ShellCOM'){
                $item=$shell.NameSpace($dir).ParseName('Zulu')
                if(!$item){throw 'Missing inverse Shell item'}
            }
            $timer.Start()
            if($side -eq 'Rust'){Send-HistoryKey $undo}else{$item.Name='Alpha'}
            while($true){
                try{
                    if(![IO.File]::Exists($next) -and [IO.File]::ReadAllText($old) -ceq 'payload' -and
                       [IO.File]::ReadAllText($other) -ceq 'unchanged'){break}
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Undo timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            Wait-Renamed $dir 'Alpha' 2 ($side -eq 'Rust')
            if($side -eq 'Rust'){Wait-Status 'Rename undone'}
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoRename';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($operationName in 'RenameFile','UndoRename'){
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $operationName -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw "Incomplete $operationName pairs"}
        Write-Host "RENAME $operationName $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}

# Compare only the Enter dispatch policy. The same preview prepares the draft
# on its normal worker before each trial. Test controls exist only in probe.exe.
$phases=@('Dispatch','Work','Delivery')
foreach($trial in 0..20){
    $order=if($trial%2){'Reuse','Fresh'}else{'Fresh','Reuse'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "Worker-$trial-$side"
        $null=[IO.Directory]::CreateDirectory($dir)
        $old=Join-Path $dir 'Alpha'
        $next=Join-Path $dir 'Zulu'
        $other=Join-Path $dir 'Middle'
        [IO.File]::WriteAllText($old,'payload')
        [IO.File]::WriteAllText($other,'unchanged')
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Visit-Transfer $dir 2
            Start-RenameEdit 'Alpha'
            Set-AddressText 'Zulu'
            $policy=if($side -eq 'Fresh'){1}else{2}
            if(![Nav]::SetProp($frames.Rust,'Lacksan.Edit.Strategy',[intptr]$policy) -or
               ![Nav]::SetProp($frames.Rust,'Lacksan.Edit.Observed',[intptr]3)){
                throw 'Worker policy setup failed'
            }
            foreach($phase in $phases){
                if(![Nav]::SetProp($frames.Rust,"Lacksan.Edit.$phase",[intptr](-1))){throw 'Phase reset failed'}
            }
            $timer.Start()
            Send-Key $address 13
            Wait-Renamed $dir 'Zulu' 2 $true
            $timer.Stop()
            if([Nav]::GetProp($frames.Rust,'Lacksan.Edit.Observed').ToInt32() -ne $policy){
                throw "Unexpected worker strategy for $side"
            }
            if([IO.File]::Exists($old) -or [IO.File]::ReadAllText($next) -cne 'payload' -or
               [IO.File]::ReadAllText($other) -cne 'unchanged'){throw 'Worker file parity failed'}
            foreach($phase in $phases){
                $raw=[Nav]::GetProp($frames.Rust,"Lacksan.Edit.$phase").ToInt64()
                if($raw -lt 1){throw "Missing worker phase $phase"}
                $Rows.Add([pscustomobject]@{operation="F2$phase";variant=$side;trial=$trial;ms=(($raw-1)/1000.0);status='ok'})
            }
            $status='ok'
        }finally{
            $timer.Stop()
            $Rows.Add([pscustomobject]@{operation='F2Ready';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            if(![Nav]::SetProp($frames.Rust,'Lacksan.Edit.Strategy',[intptr]2)){throw 'Worker reset failed'}
        }
    }
}
foreach($metric in 'F2Dispatch','F2Work','F2Delivery','F2Ready'){
    foreach($side in 'Fresh','Reuse'){
        $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw "Incomplete $metric $side"}
        Write-Host "WORKER $metric $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
}

& "$PSScriptRoot/rename-refresh-test.ps1" -Fixture $Fixture -Rows $Rows
