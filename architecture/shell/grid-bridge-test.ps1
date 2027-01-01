# Extend the paired-window fixture. Keep one desktop writer and two readers.
param($Rows)
$ErrorActionPreference='Stop'
$anchor=$targetDir
$outgoing=Join-Path $anchor 'Outgoing'
$inbox=Join-Path $personal 'Inbox'
$child=Join-Path $inbox 'Child'
$sourceFile=Join-Path $outgoing 'Alpha.bin'
$dst=Join-Path $inbox 'Alpha.bin'
$null=[IO.Directory]::CreateDirectory($outgoing)
[IO.File]::Copy($src,$sourceFile)
Wait-PeerCount 4
Enter-PeerFolder 'Outgoing'
$targetDir=$outgoing
Wait-PeerCount 1
$sender=$list
$sourceFrame=$peer
$startRow=[PeerGrid]::FirstRow($sender)
function Post-Bridge($event,$flags,$point){
    if(![Nav]::PostMessage($sender,$event,[intptr]$flags,[intptr]$point)){throw 'Bridge event delivery failed'}
}
function Hover-Bridge {
    Post-Bridge 0x201 1 $startRow
    Post-Bridge 0x200 1 $space
    Wait-Status 'Copy between folders'
}
$null=[IO.Directory]::CreateDirectory($child)
Await-View Rust $personal 7
# A live grid can reflow as the second folder arrives. Select its verified
# accessible icon directly, independent of the native End key's layout.
$destinationIcon=Icon-Point 2 'Inbox'
Post-Grid 0x201 1 $destinationIcon
Post-Grid 0x202 0 $destinationIcon
Wait-Selection $grid 2
Send-GridChord $grid 13
$limit=[Diagnostics.Stopwatch]::StartNew()
do{
    [Threading.Thread]::Sleep(10)
    $peer=[PeerGrid]::Find($inbox,$app.Id)
    if($limit.ElapsedMilliseconds -gt 8000){throw 'Missing second companion'}
}while($peer -eq [intptr]::Zero)
try{
    $list=Await-Control $peer 15
    $targetDir=$inbox
    Wait-PeerCount 1
    Send-GridChord $grid 13
    Wait-Status 'Folder already open'
    [PeerGrid]::Arrange($peer,$sourceFrame)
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
    Await-View Rust $personal 8
    Send-GridChord $grid 0x59
    Wait-Status 'Copy restored'
    Wait-PeerCount 2
    Wait-Selection $grid 2
    if([Nav]::RowName($grid,3) -cne 'Inbox'){throw 'Bridge redo selected a different icon'}
    if(!(Test-PeerBytes) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($sourceFile)) -cne $bytes['Alpha.bin']){
        throw 'Bridge replay changed bytes'
    }
}finally{
    $null=[Nav]::PostMessage($peer,0x10,[intptr]::Zero,[intptr]::Zero)
}
[PeerGrid]::Arrange($frames.Rust,$sourceFrame)
$peer=$sourceFrame
$list=$sender
Send-Key $list 0x25 $true
$targetDir=$anchor
Wait-PeerCount 4
Send-Key $grid 36
Wait-Selection $grid 0
Wait-Status '8 items'
Write-Host 'BRIDGE PASS duplicate refusal, Escape, same-path revisit refusal, direct copy, shared undo, redo and source bytes'
