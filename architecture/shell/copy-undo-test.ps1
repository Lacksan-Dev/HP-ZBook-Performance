# Run inside the disposable preview after the existing transfer and rename probes.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
function Send-CopyHistory([int]$key){
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]$key,[intptr]1)){throw 'History delivery failed'}
}
function Check-Payload($path){
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -cne $payload){throw 'Copy history payload changed'}
}
function Paste-One($dir){
    Visit-Transfer $dir 0
    Send-Transfer 0x302
    Wait-Status '1 copied'
    Await-View Rust $dir 1
    Check-Payload (Join-Path $dir $name)
}

$name='item1.bin'
$payload=$expected[$name]
$original=Join-Path $source $name
Visit-Transfer $source 8
[Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name))
Send-Transfer 0x301
Wait-Status '1 ready to paste'
$undo=0x5a
$redo=0x59
$dir=Join-Path $Fixture 'CopyHistory'
$null=[IO.Directory]::CreateDirectory($dir)
Paste-One $dir
$copy=Join-Path $dir $name
$stamp=[IO.File]::GetLastWriteTimeUtc($copy)
$changed=[IO.File]::ReadAllBytes($copy)
$changed[11]=17
[IO.File]::WriteAllBytes($copy,$changed)
[IO.File]::SetLastWriteTimeUtc($copy,$stamp)
Send-CopyHistory $undo
Wait-Status 'Copy changed'
if([IO.File]::ReadAllBytes($copy)[11] -ne 17){throw 'Undo changed an edited file'}
$held=Join-Path $dir 'held.bin'
[IO.File]::Move($copy,$held)
[IO.File]::Copy($original,$copy)
[IO.File]::SetLastWriteTimeUtc($copy,$stamp)
Await-View Rust $dir 2
Send-CopyHistory $undo
Wait-Status 'Copy unavailable'
Check-Payload $copy
if([IO.File]::ReadAllBytes($held)[11] -ne 17){throw 'Replacement altered held file'}

# Keep Both must track the actual output. A pre-existing recovery folder is reserved.
$null=[IO.Directory]::CreateDirectory((Join-Path $Fixture 'Lacksan Undo 1'))
Send-Transfer 0x302
Answer-Conflict 6
Wait-Status '1 copied'
Await-View Rust $dir 3
$numbered=Join-Path $dir 'item1 (2).bin'
$parked=Join-Path $Fixture 'Lacksan Undo 2\item1 (2).bin'
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 2
Check-Payload $copy
Check-Payload $parked
if([IO.File]::Exists($numbered)){throw 'Undo left numbered copy'}
[IO.File]::WriteAllText($numbered,'occupied')
Await-View Rust $dir 3
Send-CopyHistory $redo
Wait-Status 'Name exists'
Check-Payload $parked
if([IO.File]::ReadAllText($numbered) -cne 'occupied'){throw 'Redo overwrote conflict'}
[IO.File]::Move($numbered,(Join-Path $dir 'spare'))
Send-CopyHistory $redo
Wait-Status 'Copy restored'
Await-View Rust $dir 4
Assert-Selection 'item1 (2).bin'
Check-Payload $numbered
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 3
Check-Payload $parked
[IO.File]::WriteAllText($parked,'edited')
Send-CopyHistory $redo
Wait-Status 'Copy changed'
if([IO.File]::Exists($numbered) -or [IO.File]::ReadAllText($parked) -cne 'edited'){throw 'Edited recovery file moved'}
Write-Host 'COPY UNDO PASS same-size edit, replacement, numbered target, recovery conflict, redo, selection and recovery edit'

# Both sides start with the same prepared 4 KiB paste. Time recovery directory
# creation, relocation and byte observation, then check the preview separately.
$shell=New-Object -ComObject Shell.Application
$slot=2
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $slot++
        $dir=Join-Path $Fixture "UndoCopy-$side-$trial"
        $recovery=Join-Path $Fixture "Lacksan Undo $slot"
        $copy=Join-Path $dir $name
        $parked=Join-Path $recovery $name
        $null=[IO.Directory]::CreateDirectory($dir)
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Paste-One $dir
            $timer.Start()
            if($side -eq 'Rust'){
                Send-CopyHistory $undo
            }else{
                $null=[IO.Directory]::CreateDirectory($recovery)
                $shell.NameSpace($recovery).MoveHere($copy,0x414)
            }
            while($true){
                try{
                    if(![IO.File]::Exists($copy) -and [IO.File]::Exists($parked)){
                        Check-Payload $parked
                        Check-Payload $original
                        break
                    }
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Recovery timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){Wait-Status 'Copy undone'}
            Await-View Rust $dir 0
            if([IO.Directory]::GetFiles($recovery).Length -ne 1){throw 'Recovery count mismatch'}
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoCopy';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'UndoCopy' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete copy undo pairs'}
    Write-Host "COPY UNDO $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}
& "$PSScriptRoot/batch-undo-test.ps1" -Fixture $Fixture -Rows $Rows
