# Both companions already show 2,048 entries. Post only to the fixture's
# source report and measure the same four KiB payload used by GridVirtualKeys.
param($Rows)
$ErrorActionPreference='Stop'
$sender=$sourceReport
[PeerGrid]::Arrange($peer,$sourceFrame)
$strip=Await-Control $peer 37
if([Nav]::RowName($strip,0) -cne 'Drop here to copy into this folder'){throw 'Virtual destination label missing'}
$startRow=(5 -shl 16) -bor 12
$space=[PeerGrid]::ReturnPoint($strip,$sender,((8 -shl 16) -bor 40))
$occupied=[PeerGrid]::ReturnPoint($report,$sender,((5 -shl 16) -bor 40))
$bottom=(([PeerGrid]::Height($sender)-3) -shl 16) -bor 80
function Prepare-VirtualDrag {
    Send-Key $sender 36
    Wait-Selection $sender 0
    if([Nav]::List($sender,0x1027,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){throw 'Virtual source failed to scroll home'}
    Send-Key $report 36
    Wait-Selection $report 0
    Wait-PeerLabel $peer '2048 items'
}
function Wait-DragScroll {
    $limit=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::List($sender,0x1027,[intptr]::Zero,[intptr]::Zero).ToInt32() -le 0){
        if($limit.ElapsedMilliseconds -gt 5000){throw 'Virtual edge scroll timeout'}
        [Threading.Thread]::Sleep(5)
    }
}
function Wait-DragReplay($key,$label,$count){
    Send-GridChord $report $key
    Wait-PeerLabel $peer $label
    Wait-Status $label
    Wait-PeerCount $count
    Await-View Rust $personal ([IO.Directory]::GetFileSystemEntries($personal).Length)
}
# A click on the unselected first row must set the caret and selection mark.
Prepare-VirtualDrag
Send-Key $sender 40
Wait-Selection $sender 1
Post-Bridge 0x201 1 $startRow
Post-Bridge 0x202 0 $startRow
Wait-Selection $sender 0
if([Nav]::List($sender,0x1042,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){throw 'Virtual click anchor lost'}
Hover-Bridge
Send-Key $sender 27
Wait-Status 'Drop cancelled'
Hover-Bridge
Post-Bridge 0x202 0 $occupied
Wait-Status 'Drop cancelled'
if([IO.File]::Exists($dst)){throw 'Virtual row accepted a drop'}

# Start on Alpha, then hold the pointer at the bottom until Alpha is above
# the viewport. The copy must use the original selection, even after scrolling.
Post-Bridge 0x201 1 $startRow
Post-Bridge 0x200 1 $bottom
Wait-DragScroll
Post-Bridge 0x200 1 $space
Wait-Status 'Copy between folders'
Post-Bridge 0x202 0 $space
Wait-PeerLabel $peer '1 copied'
Wait-Status '1 copied'
Wait-PeerCount 2049
Wait-ReportOutput 2048
if(!(Test-PeerBytes)){throw 'Scroll changed dragged source'}
Wait-DragReplay 0x5a 'Copy undone' 2048
if([IO.File]::Exists($dst)){throw 'Drag undo left a copy'}
Wait-DragReplay 0x59 'Copy restored' 2049
if(!(Test-PeerBytes)){throw 'Drag redo lost bytes'}
Wait-DragReplay 0x5a 'Copy undone' 2048
Write-Host 'VIRTUAL PASS click, Escape, row refusal, edge scroll, original source, undo and redo'

Measure-Peer 'GridVirtualDrag' $child $outgoing {
    Prepare-VirtualDrag
    Hover-Bridge
} {Post-Bridge 0x202 0 $space} 2048 {Wait-ReportOutput 2048}
if([Convert]::ToBase64String([IO.File]::ReadAllBytes($sourceFile)) -cne $bytes['Alpha.bin'] -or
   [IO.Directory]::GetFileSystemEntries($child).Length -ne 2048){throw 'Virtual drag changed fixture'}
Write-Host 'VIRTUAL PASS matched virtual drag byte parity and visible selection'
