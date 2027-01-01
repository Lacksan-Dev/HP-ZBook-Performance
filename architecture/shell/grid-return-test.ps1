# Runs inside the paired-window fixture after the nested copy checks.
param($Rows)
$ErrorActionPreference='Stop'
$anchor=$targetDir
$returnDir=Join-Path $anchor 'HeldReturn'
$null=[IO.Directory]::CreateDirectory($returnDir)
$name='Return.bin'
$sourceFile=Join-Path $returnDir $name
$outputFile=Join-Path $personal $name
[IO.File]::Copy($src,$sourceFile)
function Post-Return($event,$flags,$point){
    if(![Nav]::PostMessage($list,$event,[intptr]$flags,[intptr]$point)){throw 'Return event delivery failed'}
}
function Hover-Return {
    Post-Return 0x201 1 $startRow
    Post-Return 0x200 1 $space
    Wait-Status 'Copy to desktop'
}
# Shell copy can publish temporary entries. A matching count by itself
# cannot establish that the final names have reached the accessible view.
function Wait-ReturnGrid([int]$undoCount,[bool]$present){
    $expected=@('Alpha.bin','HeldCopy')
    foreach($i in 1..$undoCount){$expected+="Lacksan Undo $i"}
    if($present){$expected+='Return.bin'}
    $expected+='Shared'
    Await-View Rust $personal $expected.Count
    $wait=[Diagnostics.Stopwatch]::StartNew()
    do{
        $bad=0
        foreach($child in 1..$expected.Count){
            try{$visible=[Nav]::RowName($grid,$child)}catch{$visible=$null}
            if($visible -cne $expected[$child-1]){$bad=$child;break}
        }
        if(!$bad -and [Nav]::Ready($frames.Rust,$lists.Rust,("Lacksan | "+$personal),$expected.Count)){return}
        [Threading.Thread]::Sleep(10)
    }while($wait.ElapsedMilliseconds -lt 6000)
    throw "Return grid mismatch at child $bad, expected $($expected.Count) entries, visible label $visible"
}
function Test-ReturnBytes {
    try{return [Convert]::ToBase64String([IO.File]::ReadAllBytes($outputFile)) -ceq $bytes['Alpha.bin']}
    catch [IO.IOException]{return $false}
}
$targetDir=$anchor
Wait-PeerCount 3
Enter-PeerFolder 'HeldReturn'
$targetDir=$returnDir
Wait-PeerCount 1
$startRow=[PeerGrid]::FirstRow($list)
$space=[PeerGrid]::ReturnPoint($grid,$list,0)
$occupied=[PeerGrid]::ReturnPoint($grid,$list,$origin.ToInt32())
if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]13)){throw 'Return gate setup failed'}
Hover-Return
Send-Key $list 27
Wait-Status 'Drop cancelled'
Hover-Return
Post-Return 0x202 0 $occupied
Wait-Status 'Drop cancelled'
if([IO.File]::Exists($outputFile)){throw 'Cancelled return wrote output'}

$shell=New-Object -ComObject Shell.Application
$item=$shell.NameSpace($targetDir).ParseName($name)
$folder=$shell.NameSpace($personal)
if(!$item -or !$folder){throw 'Return Shell fixture missing'}
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            if($side -eq 'Rust'){Hover-Return}
            $timer.Start()
            if($side -eq 'Rust'){Post-Return 0x202 0 $space}
            else{$folder.CopyHere($item,0x414)}
            while(!(Test-ReturnBytes)){
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Return byte timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){Wait-Status '1 copied'}
            Wait-ReturnGrid 2 $true
            [IO.File]::Move($outputFile,(Join-Path $Base "Return-$side-$trial.bin"))
            Wait-ReturnGrid 2 $false
            $status='ok'
        }finally{
            $timer.Stop()
            $Rows.Add([pscustomobject]@{operation='GridReturn';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
$null=[Runtime.InteropServices.Marshal]::ReleaseComObject($item)
$null=[Runtime.InteropServices.Marshal]::ReleaseComObject($folder)
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'GridReturn' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete return pairs'}
    Write-Host "RETURN $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}
Hover-Return
Post-Return 0x202 0 $space
Wait-Status '1 copied'
Await-View Rust $personal 6
Send-GridChord $grid 0x5a
Wait-Status 'Copy undone'
if([IO.File]::Exists($outputFile)){throw 'Return undo left a copy'}
Send-GridChord $grid 0x59
Wait-Status 'Copy restored'
Wait-ReturnGrid 3 $true
Wait-Selection $grid 5
if(!(Test-ReturnBytes)){throw 'Return redo bytes'}
[IO.File]::Move($outputFile,(Join-Path $Base 'Return-redo.bin'))
Wait-ReturnGrid 3 $false
Send-Key $grid 36
Wait-Selection $grid 0
Wait-Status '6 items'

# Substitute the source after release. Both names still exist, with different IDs.
if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr](-1))){throw 'Return gate reset failed'}
Hover-Return
Post-Return 0x202 0 $space
$clock=[Diagnostics.Stopwatch]::StartNew()
while([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne 13){
    if($clock.ElapsedMilliseconds -gt 4000){throw 'Return gate timeout'}
    [Threading.Thread]::Sleep(2)
}
$saved=Join-Path $Base 'ReturnOriginal'
[IO.Directory]::Move($targetDir,$saved)
$null=[IO.Directory]::CreateDirectory($returnDir)
[IO.File]::WriteAllText($sourceFile,'replacement')
if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]13)){throw 'Return release failed'}
Wait-Status 'Copy failed'
if([IO.File]::Exists($outputFile) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $saved $name))) -cne $bytes['Alpha.bin']){
    throw 'Return crossed source identities'
}
Send-Key $list 0x25 $true
$targetDir=$anchor
Wait-PeerCount 3
Write-Host 'RETURN PASS Escape, occupied icon, byte parity, live grid, desktop undo, redo and changed source refusal'
