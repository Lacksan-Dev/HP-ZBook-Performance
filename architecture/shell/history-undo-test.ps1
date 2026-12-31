# Child of batch-undo-test.ps1. Reuse its disposable preview and fixture only.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
$name='item1.bin'
$numbered='item1 (2).bin'
$original=Join-Path $source $name
$payload=$expected[$name]
Visit-Transfer $source 8
[Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name))
Send-Transfer 0x301
Wait-Status '1 ready to paste'

function New-PastePair($dir){
    $null=[IO.Directory]::CreateDirectory($dir)
    Paste-One $dir
    Send-Transfer 0x302
    Answer-Conflict 6
    Wait-Status '1 copied'
    Await-View Rust $dir 2
    Check-Payload (Join-Path $dir $name)
    Check-Payload (Join-Path $dir $numbered)
}
function Reset-HistorySignal {
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Replay.Complete',[intptr]2)){throw 'Signal reset failed'}
}
function Wait-HistorySignal($label){
    # Repeated commands can have the same status text. Require a new completion.
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Replay.Complete').ToInt32() -ne 1){
        if($clock.ElapsedMilliseconds -gt 5000){throw "History completion missing for $label"}
        [Threading.Thread]::Sleep(1)
    }
    Wait-Status $label
}
function Invoke-HistoryStep($key,$label,$count){
    Reset-HistorySignal
    Send-CopyHistory $key
    Wait-HistorySignal $label
    Await-View Rust $dir $count
}

$dir=Join-Path $Fixture 'HistorySafety'
New-PastePair $dir
$newer=Next-Recovery
Invoke-HistoryStep $undo 'Copy undone' 1
Check-Payload (Join-Path $newer $numbered)
$older=Next-Recovery
$lock=[IO.File]::Open((Join-Path $dir $name),'Open','Read','None')
try{
    Invoke-HistoryStep $undo 'Copy unavailable' 1
}finally{$lock.Dispose()}
if([IO.Directory]::Exists($older)){throw 'Locked second undo reserved a folder'}
Invoke-HistoryStep $undo 'Copy undone' 0
Check-Payload (Join-Path $older $name)
Check-Payload (Join-Path $newer $numbered)
Send-CopyHistory $undo
Wait-Status 'Nothing to undo'
Invoke-HistoryStep $redo 'Copy restored' 1
Assert-Selection $name
Check-Payload (Join-Path $dir $name)
Check-Payload (Join-Path $newer $numbered)
Invoke-HistoryStep $redo 'Copy restored' 2
Assert-Selection $numbered
Check-Payload (Join-Path $dir $numbered)
Invoke-HistoryStep $undo 'Copy undone' 1
# A skipped paste must preserve redo. A successful one replaces it.
Send-Transfer 0x302
Answer-Conflict 7
Wait-Status '0 copied, 1 skipped'
Invoke-HistoryStep $redo 'Copy restored' 2
Invoke-HistoryStep $undo 'Copy undone' 1
Send-Transfer 0x302
Answer-Conflict 6
Wait-Status '1 copied'
Await-View Rust $dir 2
Send-CopyHistory $redo
Wait-Status 'Nothing to redo'
$newBranch=Next-Recovery
Invoke-HistoryStep $undo 'Copy undone' 1
Check-Payload (Join-Path $newBranch $numbered)
Check-Payload (Join-Path $newer $numbered)
Invoke-HistoryStep $undo 'Copy undone' 0
Check-Payload (Join-Path $older $name)
Write-Host 'HISTORY PASS two undos and redos, locked retry, selection, skip and new branch'

# Prepare identical Keep Both pairs. Each side parks the numbered copy before
# timing the older one. COM directories use a separate namespace to avoid
# consuming the preview's bounded recovery slots.
$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "UndoPrevious-$side-$trial"
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            New-PastePair $dir
            $copy=Join-Path $dir $name
            if($side -eq 'Rust'){
                $newer=Next-Recovery
                Invoke-HistoryStep $undo 'Copy undone' 1
                $older=Next-Recovery
                Reset-HistorySignal
            }else{
                $newer=Join-Path $Fixture "ReferenceNew-$trial"
                $older=Join-Path $Fixture "ReferenceOld-$trial"
                $null=[IO.Directory]::CreateDirectory($newer)
                $shell.NameSpace($newer).MoveHere((Join-Path $dir $numbered),0x414)
                Await-View Rust $dir 1
            }
            $first=Join-Path $newer $numbered
            $second=Join-Path $older $name
            Check-Payload $first
            Check-Payload $copy
            $timer.Start()
            if($side -eq 'Rust'){
                Send-CopyHistory $undo
            }else{
                $null=[IO.Directory]::CreateDirectory($older)
                $shell.NameSpace($older).MoveHere($copy,0x414)
            }
            while($true){
                try{
                    if([IO.Directory]::GetFileSystemEntries($dir).Length -eq 0 -and [IO.File]::Exists($second)){
                        Check-Payload $first
                        Check-Payload $second
                        Check-Payload $original
                        break
                    }
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Previous undo timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){Wait-HistorySignal 'Copy undone'}
            Await-View Rust $dir 0
            foreach($park in $older,$newer){
                if([IO.Directory]::GetFileSystemEntries($park).Length -ne 1){throw 'History folder parity'}
            }
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoPrevious';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'UndoPrevious' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete previous undo pairs'}
    Write-Host "HISTORY $side second undo n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

& "$PSScriptRoot/unified-history-test.ps1" -Fixture $Fixture -Rows $Rows
