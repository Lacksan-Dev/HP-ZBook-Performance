# Child of grid-bridge-test.ps1, using its two open disposable companions.
param($Rows)
$ErrorActionPreference='Stop'

function Wait-ReportOutput([int]$index){
    $zero=[intptr]::Zero
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        $top=[Nav]::List($report,0x1027,$zero,$zero).ToInt32()
        $page=[Nav]::List($report,0x1028,$zero,$zero).ToInt32()
        if([Nav]::List($report,0x1032,$zero,$zero).ToInt32() -eq 1 -and
           [Nav]::List($report,0x100c,[intptr](-1),[intptr]2).ToInt32() -eq $index -and
           [Nav]::List($report,0x100c,[intptr](-1),[intptr]1).ToInt32() -eq $index -and
           [Nav]::List($report,0x1042,$zero,$zero).ToInt32() -eq $index -and
           $index -ge $top -and $index -lt ($top+$page) -and
           [Nav]::RowName($report,($index+1)) -ceq 'Alpha.bin'){return}
        if($limit.ElapsedMilliseconds -gt 5000){throw "Virtual output unavailable at $index (top $top page $page)"}
        [Threading.Thread]::Sleep(1)
    }while($true)
}
function Replay-Boundary($control,$key,$message,$count){
    Send-GridChord $control $key
    Wait-PeerLabel $peer $message
    Wait-Status $message
    Wait-PeerCount $count
    Await-View Rust $personal ([IO.Directory]::GetFileSystemEntries($personal).Length)
    if($count -eq 1023){
        if([IO.File]::Exists($dst) -or ![Nav]::IsWindowVisible($list)){throw 'Undo missed plain list'}
    }elseif(!(Test-PeerBytes) -or ![Nav]::IsWindowVisible($report)){throw 'Redo missed virtual list'}
}

# Return to HeldCopy. Its probe gate allows cancellation before a write.
Send-Key $list 0x25 $true
$targetDir=$inbox
Wait-PeerCount 3
foreach($i in 1..2046){
    [IO.File]::WriteAllText((Join-Path $outgoing ('Z-{0:D4}' -f $i)),'source')
    if($i -le 1023){[IO.File]::WriteAllText((Join-Path $child ('000-{0:D4}' -f $i)),'dest')}
}
$sourceReport=Await-Control $sourceFrame 13
$sourceWait=[Diagnostics.Stopwatch]::StartNew()
while(![Nav]::Ready($sourceFrame,$sender,("Lacksan | "+$outgoing),2048)){
    if($sourceWait.ElapsedMilliseconds -gt 8000){throw 'Virtual source refresh timeout'}
    [Threading.Thread]::Sleep(5)
}
Send-Key $sourceReport 36
Wait-Selection $sourceReport 0
if([Nav]::RowName($sourceReport,1) -cne 'Alpha.bin'){throw 'Wrong virtual source'}
Send-GridChord $sourceReport 0x43
Wait-PeerLabel $sourceFrame '1 ready to paste'
Send-Key $sourceReport 35
Wait-Selection $sourceReport 2047

Enter-PeerFolder 'HeldCopy'
$targetDir=$child
$dst=Join-Path $child 'Alpha.bin'
Wait-PeerCount 1023
Send-GridChord $list 0x56
Wait-PeerLabel $peer '1 copied'
Wait-Status '1 copied'
Wait-PeerCount 1024
$report=Await-Control $peer 13
Wait-ReportOutput 1023
if(!(Test-PeerBytes)){throw 'Virtual switch lost staged bytes'}
Replay-Boundary $report 0x5a 'Copy undone' 1023
Replay-Boundary $list 0x59 'Copy restored' 1024
Replay-Boundary $report 0x5a 'Copy undone' 1023
Write-Host 'VIRTUAL PASS staged source, 1023/1024 switch, undo, redo and return'

foreach($i in 1024..2048){
    [IO.File]::WriteAllText((Join-Path $child ('000-{0:D4}' -f $i)),'dest')
}
Wait-PeerCount 2048
$report=Await-Control $peer 13
if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr](-1))){throw 'Virtual gate setup failed'}
try{
    Send-GridChord $report 0x56
    Wait-Probe 5
    Wait-PeerLabel $peer 'Copying 0/1'
    Send-Key $report 27
    Wait-PeerLabel $peer 'Stopping copy'
}finally{
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Virtual gate release failed'}
}
Wait-PeerLabel $peer 'Stopped, 0 copied'
Wait-Status 'Stopped, 0 copied'
if([IO.Directory]::GetFileSystemEntries($child).Length -ne 2048 -or [IO.File]::Exists($dst)){throw 'Escape left output'}

$focus=[PeerGrid]::Focus($peer)
Measure-Peer 'GridVirtualKeys' $child $outgoing {
    Send-Key $report 36
    Wait-Selection $report 0
    Wait-PeerLabel $peer '2048 items'
} {Send-GridChord $report 0x56} 2048 {Wait-ReportOutput 2048}
if([PeerGrid]::Focus($peer) -ne $focus -or
   [Convert]::ToBase64String([IO.File]::ReadAllBytes($sourceFile)) -cne $bytes['Alpha.bin']){
    throw 'Virtual paste changed focus or source bytes'
}
Write-Host 'VIRTUAL PASS Escape, retry, accessible output, focus, viewport and byte parity'

& "$PSScriptRoot/grid-virtual-drag-test.ps1" -Rows $Rows

# Restore the empty destination for the closed-source test.
Send-Key $report 0x25 $true
$targetDir=$inbox
Wait-PeerCount 3
if([Nav]::IsWindowVisible([Nav]::GetDlgItem($peer,37))){throw 'Drop target survived plain list transition'}
Enter-PeerFolder 'RefreshRace'
$targetDir=$race
Wait-PeerCount 0
