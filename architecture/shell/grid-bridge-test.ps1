# Start with exactly two icons in a fresh fixture, independent of earlier
# recovery folders, in-flight watcher events and previous selections.
param($Base,$Rows)
$ErrorActionPreference='Stop'
$personal=Join-Path $Base 'Personal'
$outgoing=Join-Path $personal 'Outgoing'
$inbox=Join-Path $personal 'Inbox'
$child=Join-Path $inbox 'Child'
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
    Enter-PeerFolder 'Child'
    $targetDir=$child
    Wait-PeerCount 0
    Send-Key $list 0x25 $true
    $targetDir=$inbox
    Wait-PeerCount 1
    Post-Bridge 0x202 0 $space
    Wait-Status 'Drop cancelled'
    if([IO.File]::Exists($dst) -or [IO.Directory]::GetFileSystemEntries($child).Length){throw 'Bridge crossed visits'}

    Measure-Peer 'GridBridge' $inbox $outgoing {Hover-Bridge} {Post-Bridge 0x202 0 $space}
    Hover-Bridge
    Post-Bridge 0x202 0 $space
    Wait-Status '1 copied'
    Wait-PeerCount 2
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
}finally{
    foreach($window in $peer,$sourceFrame){
        if(!$app.HasExited -and $window -ne [intptr]::Zero){$null=[Nav]::PostMessage($window,0x10,[intptr]::Zero,[intptr]::Zero)}
    }
    Close-Host $app
}
Write-Host 'BRIDGE PASS duplicate refusal, Escape, same-path revisit refusal, direct copy, shared undo, redo and source bytes'
