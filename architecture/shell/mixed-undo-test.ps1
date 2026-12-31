# Runs inside the disposable copy preview. All input targets its own controls.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
$mixed=Join-Path $Fixture 'MixedInput'
$folders=@('Alpha','Alpha\Empty','Beta','Beta\Deep')
$payloads=@{'Alpha\a.bin'='item1.bin';'Beta\Deep\b.bin'='item2.bin';'loose.bin'='item3.bin'}
foreach($entry in $folders){$null=[IO.Directory]::CreateDirectory((Join-Path $mixed $entry))}
foreach($entry in $payloads.Keys){
    [IO.File]::Copy((Join-Path $source $payloads[$entry]),(Join-Path $mixed $entry))
}

function Test-Mixed($dir){
    try{
        if([IO.Directory]::GetFileSystemEntries($dir,'*',[IO.SearchOption]::AllDirectories).Length -ne 7){return $false}
        foreach($entry in $folders){
            if(![IO.Directory]::Exists([IO.Path]::Combine($dir,$entry))){return $false}
        }
        foreach($entry in $payloads.Keys){
            $data=[IO.File]::ReadAllBytes([IO.Path]::Combine($dir,$entry))
            if([Convert]::ToBase64String($data) -cne $expected[$payloads[$entry]]){return $false}
        }
    }catch [IO.IOException]{return $false}
    return $true
}
function Paste-Mixed($dir){
    $null=[IO.Directory]::CreateDirectory($dir)
    Visit-Transfer $dir 0
    Send-Transfer 0x302
    Wait-Status '3 copied'
    Await-View Rust $dir 3
    if(!(Test-Mixed $dir)){throw 'Initial mixed parity'}
}

Visit-Transfer $mixed 3
$null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](2 -shl 16))
Send-Transfer 0x301
Wait-Status '3 ready to paste'

# Inject a late edit into the second tree after the whole selection moved.
$dir=Join-Path $Fixture 'HeldMixed'
Paste-Mixed $dir
$recovery=Next-Recovery
Send-CopyHistory $undo
try{
    Wait-Probe 9
    if([IO.Directory]::GetFileSystemEntries($dir).Length -or
        [IO.Directory]::GetFileSystemEntries($recovery).Length -ne 3){throw 'Missing roots during hold'}
    [IO.File]::WriteAllText((Join-Path $recovery 'Beta\Deep\late.bin'),'retain')
}finally{
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]9)){throw 'Mixed release failed'}
}
Wait-Status 'Copy changed'
Await-View Rust $dir 3
$late=Join-Path $dir 'Beta\Deep\late.bin'
if([IO.File]::ReadAllText($late) -cne 'retain' -or
    [IO.Directory]::GetFileSystemEntries($recovery).Length){throw 'Partial rollback after late edit'}
[IO.File]::Move($late,(Join-Path $Fixture 'SavedLateEdit'))
if(!(Test-Mixed $dir)){throw 'Mixed rollback lost content'}

$dir=Join-Path $Fixture 'MixedRetry'
Paste-Mixed $dir
$recovery=Next-Recovery
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 0
if(!(Test-Mixed $recovery)){throw 'Incomplete mixed recovery'}
$occupied=Join-Path $dir 'loose.bin'
[IO.File]::WriteAllText($occupied,'occupied')
Await-View Rust $dir 1
Send-CopyHistory $redo
Wait-Status 'Name exists'
if(!(Test-Mixed $recovery) -or [IO.File]::ReadAllText($occupied) -cne 'occupied'){
    throw 'Conflict split the mixed selection'
}
[IO.File]::Move($occupied,(Join-Path $Fixture 'SavedMixedName'))
Await-View Rust $dir 0
Send-CopyHistory $redo
Wait-Status 'Copy restored'
Await-View Rust $dir 3
Assert-Marked @('Alpha','Beta','loose.bin')
if(!(Test-Mixed $dir) -or [IO.Directory]::GetFileSystemEntries($recovery).Length){throw 'Mixed redo parity'}
Write-Host 'MIXED PASS late edit preserved, full rollback, conflict retry, selection and redo parity'

$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "UndoMixed-$side-$trial"
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Paste-Mixed $dir
            $recovery=Next-Recovery
            if($side -eq 'ShellCOM'){
                $items=$shell.NameSpace($dir).Items()
                if($items.Count -ne 3){throw 'Reference selection size'}
            }
            $timer.Start()
            if($side -eq 'Rust'){
                Send-CopyHistory $undo
            }else{
                $null=[IO.Directory]::CreateDirectory($recovery)
                $shell.NameSpace($recovery).MoveHere($items,0x414)
            }
            while($true){
                if([IO.Directory]::GetFileSystemEntries($dir).Length -eq 0 -and
                    (Test-Mixed $recovery) -and (Test-Mixed $mixed)){break}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Mixed recovery timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){Wait-Status 'Copy undone'}
            Await-View Rust $dir 0
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoMixed';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'UndoMixed' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete mixed pairs'}
    Write-Host "MIXED $side 4 directories 3x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

# A paste can succeed while the combined selection exceeds the history budget.
foreach($n in 1..26){
    $null=[IO.Directory]::CreateDirectory((Join-Path $mixed "Alpha\Extra$n"))
}
$dir=Join-Path $Fixture 'MixedTooLarge'
$null=[IO.Directory]::CreateDirectory($dir)
Visit-Transfer $dir 0
Send-Transfer 0x302
Wait-Status '3 copied'
Await-View Rust $dir 3
Send-CopyHistory $undo
Wait-Status 'Nothing to undo'
if([IO.Directory]::GetFileSystemEntries($dir,'*',[IO.SearchOption]::AllDirectories).Length -ne 33){
    throw 'Oversized selection became partially undoable'
}
Write-Host 'MIXED PASS combined entry cap leaves all 33 items in place'
