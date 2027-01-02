# Start with exactly two icons in a fresh fixture, independent of earlier
# recovery folders, in-flight watcher events and previous selections.
param($Base,$Rows)
$ErrorActionPreference='Stop'
$personal=Join-Path $Base 'Personal'
$outgoing=Join-Path $personal 'Outgoing'
$inbox=Join-Path $personal 'Inbox'
$child=Join-Path $inbox 'HeldCopy'
$sourceFile=Join-Path $outgoing 'Alpha.bin'
$dst=Join-Path $inbox 'Alpha.bin'
foreach($dir in $outgoing,$child,(Join-Path $Base 'Public')){$null=[IO.Directory]::CreateDirectory($dir)}
[IO.File]::Copy((Join-Path $reference 'Alpha.bin'),$sourceFile)
function Open-BridgeFolder([int]$row,$path){
    $name=[IO.Path]::GetFileName($path)
    $point=Icon-Point $row $name
    Post-Grid 0x201 1 $point
    Post-Grid 0x202 0 $point
    Wait-Selection $grid $row
    Send-GridChord $grid 13
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $handle=[PeerGrid]::Find($path,$app.Id)
        if($limit.ElapsedMilliseconds -gt 8000){throw "Missing companion for $name"}
    }while($handle -eq [intptr]::Zero)
    return $handle
}
function Post-Bridge($event,$flags,$point){
    if(![Nav]::PostMessage($sender,$event,[intptr]$flags,[intptr]$point)){throw 'Bridge event delivery failed'}
}
function Hover-Bridge {
    Post-Bridge 0x201 1 $startRow
    Post-Bridge 0x200 1 $space
    Wait-Status 'Copy between folders'
}
function Answer-PeerConflict([int]$choice){
    # Reuse the checked dialog helper with the destination as the only owner.
    $frames=@{Rust=$peer}
    Answer-Conflict $choice
}
function Prepare-KeyPaste {
    # Clear the previous completion label before timing the next request.
    Send-Key $grid 36
    Wait-Status '2 items'
    Send-Key $list 36
    Wait-PeerLabel $peer '1 item'
}
# Identical Rust keyboard path on the same runner. Change only whether
# the worker and desktop post completion wake-ups to the UI loops.
function Measure-KeyFeedback {
    foreach($trial in 0..10){
        $order=if($trial%2){'Wake','Timer'}else{'Timer','Wake'}
        foreach($side in $order){
            $flag=if($side -eq 'Timer'){1}else{2}
            $timer=[Diagnostics.Stopwatch]::new()
            $status='failed'
            try{
                if(![Nav]::SetProp($peer,'Lacksan.Paste.TimerOnly',[intptr]$flag)){throw 'Feedback mode setup failed'}
                Prepare-KeyPaste
                $timer.Start()
                Send-GridChord $list 0x56
                while(!(Test-PeerBytes)){
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Feedback byte timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                Wait-PeerLabel $peer '1 copied'
                $timer.Stop()
                Wait-Status '1 copied'
                Wait-PeerCount 2
                if([IO.Directory]::GetFileSystemEntries($inbox).Length -ne 2){throw 'Unexpected feedback output'}
                [IO.File]::Move($dst,(Join-Path $Base "Feedback-$side-$trial.bin"))
                Wait-PeerCount 1
                $status='ok'
            }finally{
                $timer.Stop()
                $Rows.Add([pscustomobject]@{operation='GridKeyDelivery';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    if(![Nav]::SetProp($peer,'Lacksan.Paste.TimerOnly',[intptr]2)){throw 'Feedback mode reset failed'}
    foreach($side in 'Wake','Timer'){
        $a=@($Rows|Where-Object {$_.operation -eq 'GridKeyDelivery' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete feedback pairs'}
        Write-Host "FEEDBACK $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
# Keep the same worker, source, watched destination and completion wake-ups.
# Only the copy-triggered request for a fresh snapshot varies between sides.
function Measure-RevealRefresh {
    foreach($trial in 0..20){
        $order=if($trial%2){'Immediate','Notify'}else{'Notify','Immediate'}
        foreach($side in $order){
            $flag=if($side -eq 'Notify'){1}else{2}
            $clock=[Diagnostics.Stopwatch]::new()
            $labelMs=$null
            $status='failed'
            try{
                if(![Nav]::SetProp($peer,'Lacksan.Reveal.NotifyOnly',[intptr]$flag)){throw 'Reveal policy failed'}
                Prepare-KeyPaste
                $focus=[PeerGrid]::Focus($peer)
                $clock.Start()
                Send-GridChord $list 0x56
                while(!(Test-PeerBytes)){
                    if($clock.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Refresh byte timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                Wait-PeerLabel $peer '1 copied'
                $labelMs=$clock.Elapsed.TotalMilliseconds
                Wait-PeerReveal @('Alpha.bin')
                $clock.Stop()
                Wait-Status '1 copied'
                Wait-PeerCount 2
                if([PeerGrid]::Focus($peer) -ne $focus){throw 'Refresh moved focus'}
                if([IO.Directory]::GetFileSystemEntries($inbox).Length -ne 2 -or !(Test-PeerBytes)){throw 'Refresh parity failed'}
                [IO.File]::Move($dst,(Join-Path $Base "Refresh-$side-$trial.bin"))
                Wait-PeerCount 1
                $status='ok'
            }finally{
                $clock.Stop()
                $Rows.Add([pscustomobject]@{operation='GridRefreshLabel';variant=$side;trial=$trial;ms=$labelMs;status=$status})
                $Rows.Add([pscustomobject]@{operation='GridRefreshReveal';variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    if(![Nav]::SetProp($peer,'Lacksan.Reveal.NotifyOnly',[intptr]2)){throw 'Reveal policy reset failed'}
    foreach($side in 'Immediate','Notify'){
        $a=@($Rows|Where-Object {$_.operation -eq 'GridRefreshReveal' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw 'Incomplete reveal pairs'}
        Write-Host "REFRESH GridRefreshReveal $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
}
# Replay one existing receipt. Its recovery directory was already allocated
# by the untimed undo. Compare the same native controls in both policies.
function Measure-PeerReplay([switch]$Routes) {
    $variants=if($Routes){'Desktop','Companion'}else{'Immediate','Notify'}
    $parked=Join-Path $personal 'Lacksan Undo 1\Alpha.bin'
    $marker=[Nav]::SendMessage($list,0x1a2,[intptr](-1),'HeldCopy')
    [Nav]::SelectFile($list,$marker)
    Wait-PeerReveal @('HeldCopy')
    $focus=[PeerGrid]::Focus($peer)
    foreach($trial in 0..20){
        $order=if($trial%2){$variants}else{$variants[1,0]}
        foreach($side in $order){
            $control=if($side -eq 'Companion'){$list}else{$grid}
            $flag=if($side -eq 'Notify'){1}else{2}
            if(![Nav]::SetProp($peer,'Lacksan.Reveal.NotifyOnly',[intptr]$flag)){throw 'Replay policy setup failed'}
            foreach($action in 'Undo','Redo'){
                $undoing=$action -eq 'Undo'
                $chord=if($undoing){0x5a}else{0x59}
                $label=if($undoing){'Copy undone'}else{'Copy restored'}
                $count=if($undoing){1}else{2}
                $clock=[Diagnostics.Stopwatch]::new()
                $status='failed'
                $labelMs=$null
                try{
                    $clock.Start()
                    Send-GridChord $control $chord
                    Wait-PeerLabel $peer $label
                    $labelMs=$clock.Elapsed.TotalMilliseconds
                    while($true){
                        if([Nav]::Ready($peer,$list,("Lacksan | "+$inbox),$count)){
                            $present=[Nav]::SendMessage($list,0x1a2,[intptr](-1),'Alpha.bin').ToInt32() -ge 0
                            if($present -ne $undoing){break}
                        }
                        if($clock.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Replay view timeout $action $side"}
                        [Threading.Thread]::Sleep(1)
                    }
                    $clock.Stop()
                    Wait-Status $label
                    Await-View Rust $personal 3
                    Wait-PeerReveal @('HeldCopy')
                    if([PeerGrid]::Focus($peer) -ne $focus){throw 'Replay moved companion focus'}
                    $expectedPath=if($undoing){$parked}else{$dst}
                    $absentPath=if($undoing){$dst}else{$parked}
                    if([IO.File]::Exists($absentPath) -or
                       [Convert]::ToBase64String([IO.File]::ReadAllBytes($expectedPath)) -cne $bytes['Alpha.bin'] -or
                       [Convert]::ToBase64String([IO.File]::ReadAllBytes($sourceFile)) -cne $bytes['Alpha.bin']){
                        throw "Replay parity failed $action $side"
                    }
                    if(!$undoing){Wait-Selection $grid 0}
                    $status='ok'
                }finally{
                    $clock.Stop()
                    $Rows.Add([pscustomobject]@{operation=("Grid"+$action+"Label");variant=$side;trial=$trial;ms=$labelMs;status=$status})
                    $Rows.Add([pscustomobject]@{operation=("Grid"+$action+"View");variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
                }
            }
        }
    }
    if(![Nav]::SetProp($peer,'Lacksan.Reveal.NotifyOnly',[intptr]2)){throw 'Replay policy reset failed'}
    foreach($metric in 'GridUndoView','GridRedoView'){
        foreach($side in $variants){
            $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
            if($a.Count -ne 20){throw 'Incomplete replay timings'}
            Write-Host "REPLAY $metric $side n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
        }
    }
}
function Wait-PeerScan {
    $frames=@{Rust=$peer}
    Wait-Probe 15
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Base+'" --fixture-grid') -PassThru
$peer=$sourceFrame=[intptr]::Zero
try{
    $apps=@{Rust=$app}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $app.Refresh()
        if($app.HasExited -or $limit.ElapsedMilliseconds -gt 8000){throw 'Bridge desktop unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=[Nav]::GetDlgItem($frames.Rust,15)}
    $grid=Await-Control $frames.Rust 14
    Await-View Rust $personal 2
    $sourceFrame=Open-BridgeFolder 1 $outgoing
    $peer=$sourceFrame
    $list=Await-Control $peer 15
    $targetDir=$outgoing
    Wait-PeerCount 1
    $sender=$list
    $peer=Open-BridgeFolder 0 $inbox
    $list=Await-Control $peer 15
    $targetDir=$inbox
    Wait-PeerCount 1
    Write-Host 'BRIDGE both companions ready'
    Send-GridChord $grid 13
    Wait-Status 'Folder already open'
    [PeerGrid]::Arrange($peer,$sourceFrame)
    $startRow=[PeerGrid]::FirstRow($sender)
    $space=[PeerGrid]::ReturnPoint($list,$sender,0)
    Hover-Bridge
    Send-Key $sender 27
    Wait-Status 'Drop cancelled'

    # Return to the exact same directory and screen coordinates. Only the
    # visit identity changes, so a path-only check would incorrectly copy.
    Hover-Bridge
    Enter-PeerFolder 'HeldCopy'
    $targetDir=$child
    Wait-PeerCount 0
    Send-Key $list 0x25 $true
    $targetDir=$inbox
    Wait-PeerCount 1
    Post-Bridge 0x202 0 $space
    Wait-Status 'Drop cancelled'
    if([IO.File]::Exists($dst) -or [IO.Directory]::GetFileSystemEntries($child).Length){throw 'Bridge crossed visits'}

    Measure-Peer 'GridBridge' $inbox $outgoing {Hover-Bridge} {Post-Bridge 0x202 0 $space}

    Send-GridChord $list 0x56
    Wait-PeerLabel $peer 'Copy from another folder first'
    [Nav]::SelectFile($sender,[intptr]::Zero)
    Send-GridChord $sender 0x43
    Wait-PeerLabel $sourceFrame '1 ready to paste'
    Send-GridChord $sender 0x56
    Wait-PeerLabel $sourceFrame 'Paste in the other window'
    Measure-Peer 'GridKeys' $inbox $outgoing {Prepare-KeyPaste} {Send-GridChord $list 0x56}
    Measure-KeyFeedback
    Measure-RevealRefresh
    Hover-Bridge
    Post-Bridge 0x202 0 $space
    Wait-Status '1 copied'
    Wait-PeerLabel $peer '1 copied'
    Wait-PeerCount 2
    # A sibling drop must route its duplicate prompt to the destination.
    Hover-Bridge
    Post-Bridge 0x202 0 $space
    Answer-PeerConflict 7
    Wait-PeerLabel $peer '0 copied, 1 skipped'
    Wait-Status '0 copied, 1 skipped'
    if(!(Test-PeerBytes)){throw 'Skipped drop changed existing bytes'}
    Write-Host 'BRIDGE destination conflict and skip passed'
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 1
    if([IO.File]::Exists($dst)){throw 'Bridge undo left a copy'}
    Await-View Rust $personal 3
    Send-GridChord $grid 0x59
    Wait-Status 'Copy restored'
    Wait-PeerCount 2
    Wait-Selection $grid 0
    if([Nav]::RowName($grid,1) -cne 'Inbox'){throw 'Bridge redo selected a different icon'}
    if(!(Test-PeerBytes) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($sourceFile)) -cne $bytes['Alpha.bin']){
        throw 'Bridge replay changed bytes'
    }

    Wait-PeerLabel $peer 'Copy restored'
    Measure-PeerReplay

    # Reject the source window and a locked file without advancing history.
    Send-GridChord $sender 0x5a
    Wait-PeerLabel $sourceFrame 'Different destination'
    $lock=[IO.File]::Open($dst,'Open','Read','None')
    try{
        Send-GridChord $list 0x5a
        Wait-PeerLabel $peer 'Copy unavailable'
        Wait-Status 'Copy unavailable'
    }finally{$lock.Dispose()}
    if(!(Test-PeerBytes)){throw 'Refused undo changed output'}

    # Hold between verification and publication. Escape belongs to the
    # requesting visit and the same receipt must remain available for retry.
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Hold.History',[intptr]1)){throw 'History gate failed'}
    try{
        Send-GridChord $list 0x5a
        Wait-Probe 16
        Wait-PeerLabel $peer 'Checking files'
        Send-Key $sender 27
        Wait-PeerLabel $sourceFrame '1 item'
        Wait-PeerLabel $peer 'Checking files'
        Send-Key $list 27
        Wait-PeerLabel $peer 'Stopping recovery'
        Wait-Status 'Stopping recovery'
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Hold.History',[intptr]2)){throw 'History gate reset failed'}
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]16)){throw 'History gate release failed'}
    }
    Wait-PeerLabel $peer 'Recovery cancelled'
    Wait-Status 'Recovery cancelled'
    if(!(Test-PeerBytes)){throw 'Cancelled undo changed output'}
    Measure-PeerReplay -Routes
    Write-Host 'HISTORY PASS destination isolation, locked file, local Escape and retry'

    # Copy two rows into a nested destination. Narrow the selection *after*
    # Ctrl+C so the test catches implementations that resample at paste time.
    Enter-PeerFolder 'HeldCopy'
    $targetDir=$child
    $dest=$child # Test-DropBytes uses the drag fixture's destination variable.
    Wait-PeerCount 0
    # Replay the parent receipt while its companion is visiting a child.
    # Neither the status nor the contents of that child should change.
    foreach($key in 0x5a,0x59){
        Send-GridChord $grid $key
        if($key -eq 0x5a){Wait-Status 'Copy undone'}else{Wait-Status 'Copy restored'}
        Await-View Rust $personal 3
        Wait-PeerLabel $peer '0 items'
        Wait-PeerCount 0
    }
    if(!(Test-PeerBytes)){throw 'Off-screen replay changed bytes'}
    Write-Host 'REPLAY PASS focus, independent selection, source bytes, parked bytes and child isolation'
    [IO.File]::Copy((Join-Path $reference 'Beta.bin'),(Join-Path $outgoing 'Beta.bin'))
    $limit.Restart()
    while(![Nav]::Ready($sourceFrame,$sender,("Lacksan | "+$outgoing),2)){
        if($limit.ElapsedMilliseconds -gt 6000){throw 'Keyboard source refresh timeout'}
        [Threading.Thread]::Sleep(5)
    }
    Send-GridChord $sender 0x41
    Wait-PeerLabel $sourceFrame '2 selected'
    Send-GridChord $sender 0x43
    Wait-PeerLabel $sourceFrame '2 ready to paste'
    [Nav]::SelectFile($sender,[intptr]::Zero)

    # HeldCopy pauses the probe worker before its first write. Escape in
    # the source list leaves the destination's active job untouched.
    Send-GridChord $list 0x56
    Wait-Probe 5
    Wait-PeerLabel $peer 'Copying 0/2'
    Send-Key $sender 27
    Wait-PeerLabel $sourceFrame '2 items'
    Wait-PeerLabel $peer 'Copying 0/2'
    Send-Key $list 27
    Wait-PeerLabel $peer 'Stopping copy'
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Keyboard gate release failed'}
    Wait-PeerLabel $peer 'Stopped, 0 copied'
    Wait-Status 'Stopped, 0 copied'
    if([IO.Directory]::GetFileSystemEntries($child).Length){throw 'Cancelled paste wrote files'}

    Send-GridChord $list 0x56
    Wait-PeerLabel $peer '2 copied'
    Wait-Status '2 copied'
    Wait-PeerCount 2
    Wait-PeerReveal @('Alpha.bin','Beta.bin')
    if(!(Test-DropBytes)){throw 'Keyboard snapshot byte mismatch'}

    # Skip both duplicates through the destination-owned native dialog.
    # The preceding paste must still be undoable after a zero-write skip.
    Send-GridChord $list 0x56
    Answer-PeerConflict 7
    Wait-PeerLabel $peer '0 copied, 2 skipped'
    Wait-Status '0 copied, 2 skipped'
    if(!(Test-DropBytes)){throw 'Conflict modified output'}
    Send-GridChord $list 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerLabel $peer 'Copy undone'
    Wait-PeerCount 0
    if([IO.Directory]::GetFileSystemEntries($child).Length){throw 'Keyboard undo left output'}
    Await-View Rust $personal 4
    Send-GridChord $list 0x59
    Wait-Status 'Copy restored'
    Wait-PeerLabel $peer 'Copy restored'
    Wait-PeerCount 2
    if(!(Test-DropBytes)){throw 'Keyboard redo byte mismatch'}
    Await-View Rust $personal 4
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 0

    # Place outputs below the initial viewport. A gesture during a held
    # transfer wins, while a subsequent keep-both selects the numbered roots.
    $padding=0..63|ForEach-Object {'000-{0:D2}.txt' -f $_}
    foreach($name in $padding){[IO.File]::WriteAllText((Join-Path $child $name),'pad')}
    Wait-PeerCount 64
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr](-1))){throw 'Reveal gate failed'}
    Send-GridChord $list 0x56
    Wait-Probe 5
    Send-Key $list 36
    Wait-PeerReveal @($padding[0])
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Reveal release failed'}
    Wait-PeerLabel $peer '2 copied'
    Wait-PeerCount 66
    Wait-PeerReveal @($padding[0])
    foreach($name in 'Alpha.bin','Beta.bin'){
        if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $child $name))) -cne $bytes[$name]){throw 'Override changed bytes'}
    }
    Send-GridChord $list 0x56
    Answer-PeerConflict 6
    Wait-PeerCount 68
    Wait-PeerLabel $peer '2 copied'
    Wait-PeerReveal @('Alpha (2).bin','Beta (2).bin')
    foreach($stem in 'Alpha','Beta'){
        $duplicate=Join-Path $child "$stem (2).bin"
        if([Convert]::ToBase64String([IO.File]::ReadAllBytes($duplicate)) -cne $bytes["$stem.bin"]){throw 'Keep-both reveal mismatch'}
    }
    # Recheck scrolling without a modal prompt or focus transfer.
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 66
    foreach($name in 'Alpha.bin','Beta.bin'){[IO.File]::Move((Join-Path $child $name),(Join-Path $Base "override-$name"))}
    Wait-PeerCount 64
    Send-Key $list 36
    Wait-PeerReveal @($padding[0])
    $before=[PeerGrid]::Focus($peer)
    Send-GridChord $list 0x56
    Wait-PeerLabel $peer '2 copied'
    Wait-PeerCount 66
    Wait-PeerReveal @('Alpha.bin','Beta.bin')
    if([PeerGrid]::Focus($peer) -ne $before){throw 'Reveal moved keyboard focus'}
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 64
    foreach($name in $padding){[IO.File]::Move((Join-Path $child $name),(Join-Path $Base $name))}
    Wait-PeerCount 0
    Write-Host 'REVEAL PASS held input wins, numbered roots, scrolling, multi-selection, caret, anchor, focus and undo'

    # The navigation snapshot is available while the watcher's initial
    # snapshot is held. The copy must retire it before the worker resumes.
    Send-Key $list 0x25 $true
    $targetDir=$inbox
    Wait-PeerCount 2
    $race=Join-Path $inbox 'RefreshRace'
    $null=[IO.Directory]::CreateDirectory($race)
    Wait-PeerCount 3
    Enter-PeerFolder 'RefreshRace'
    $targetDir=$race
    $external=Join-Path $race '000-other.txt'
    try{
        Wait-PeerCount 0
        Wait-PeerScan
        Send-GridChord $list 0x56
        Wait-PeerLabel $peer '2 copied'
        Wait-Status '2 copied'
        [IO.File]::WriteAllText($external,'external')
        if([Nav]::GetProp($peer,'Lacksan.Probe.State').ToInt32() -ne 15){throw 'Scan gate lost'}
        Wait-PeerCount 0
    }finally{
        if(![Nav]::SetProp($peer,'Lacksan.Probe.Release',[intptr]15)){throw 'Scan gate release failed'}
    }
    Wait-PeerCount 3
    if([Nav]::GetProp($peer,'Lacksan.Probe.OldScan').ToInt32() -ne 2){throw 'Pre-copy read was accepted'}
    Wait-PeerReveal @('Alpha.bin','Beta.bin')
    foreach($name in 'Alpha.bin','Beta.bin'){
        if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $race $name))) -cne $bytes[$name]){throw 'Refresh race changed bytes'}
    }
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 1
    if([IO.File]::ReadAllText($external) -cne 'external'){throw 'Undo changed independent data'}
    [IO.File]::Move($external,(Join-Path $Base 'external.txt'))
    Wait-PeerCount 0
    Write-Host 'REFRESH PASS pre-copy read rejected, concurrent insertion, selection and undo'

    & "$PSScriptRoot/grid-virtual-keys-test.ps1" -Rows $Rows
    Wait-PeerCount 0

    # Closing the source must invalidate its staged selection.
    if(![Nav]::PostMessage($sourceFrame,0x10,[intptr]::Zero,[intptr]::Zero)){throw 'Close source failed'}
    $limit.Restart()
    while([Nav]::IsWindowVisible($sourceFrame)){
        if($limit.ElapsedMilliseconds -gt 5000){throw 'Source remained open'}
        [Threading.Thread]::Sleep(5)
    }
    $sourceFrame=[intptr]::Zero
    Send-GridChord $list 0x56
    Wait-Status 'Copy selection expired'
    Wait-PeerLabel $peer 'Copy selection expired'
    Write-Host 'FEEDBACK PASS destination progress, isolated Escape, cancellation, retry, owned conflict, skip, history and expiration'
    if([IO.Directory]::GetFileSystemEntries($targetDir).Length){throw 'Closed source copied files'}
    Write-Host 'KEYCOPY PASS empty and same-window refusal, snapshot, nested paste, undo, redo and closed source refusal'
}finally{
    foreach($window in $peer,$sourceFrame){
        if(!$app.HasExited -and $window -ne [intptr]::Zero){$null=[Nav]::PostMessage($window,0x10,[intptr]::Zero,[intptr]::Zero)}
    }
    Close-Host $app
}
Write-Host 'BRIDGE PASS duplicate refusal, Escape, same-path revisit refusal, direct copy, shared undo, redo and source bytes'
