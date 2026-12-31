# Reuse the disposable preview, nested fixture and recovery helpers.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
function Paste-Tree($dir){
    $null=[IO.Directory]::CreateDirectory($dir)
    Visit-Transfer $dir 0
    Send-Transfer 0x302
    Wait-Status '1 copied'
    Await-View Rust $dir 1
    if(!(Test-Tree $dir)){throw 'Initial folder parity'}
}

Visit-Transfer $treeInput 1
[Nav]::SelectFile($lists.Rust,[intptr]::Zero)
Send-Transfer 0x301
Wait-Status '1 ready to paste'
$dir=Join-Path $Fixture 'UndoFolderSafety'
Paste-Tree $dir
$recovery=Next-Recovery
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 0
if(!(Test-Tree $recovery)){throw 'Folder recovery lost contents'}
$occupied=Join-Path $dir 'Bundle'
$null=[IO.Directory]::CreateDirectory($occupied)
Await-View Rust $dir 1
Send-CopyHistory $redo
Wait-Status 'Name exists'
if(!(Test-Tree $recovery) -or [IO.Directory]::GetFileSystemEntries($occupied).Length){
    throw 'Folder redo merged a collision'
}
[IO.Directory]::Move($occupied,(Join-Path $Fixture 'ReservedTreeName'))
Await-View Rust $dir 0
Send-CopyHistory $redo
Wait-Status 'Copy restored'
Await-View Rust $dir 1
Assert-Selection 'Bundle'
if(!(Test-Tree $dir) -or [IO.Directory]::GetFileSystemEntries($recovery).Length){throw 'Folder redo parity'}

$leaf=Join-Path $dir 'Bundle\Second\Deep\item8.bin'
$stamp=[IO.File]::GetLastWriteTimeUtc($leaf)
$data=[IO.File]::ReadAllBytes($leaf)
$data[201]=99
[IO.File]::WriteAllBytes($leaf,$data)
[IO.File]::SetLastWriteTimeUtc($leaf,$stamp)
Send-CopyHistory $undo
Wait-Status 'Copy changed'
if([IO.File]::ReadAllBytes($leaf)[201] -ne 99 -or [IO.Directory]::GetFileSystemEntries($recovery).Length){
    throw 'Moved an edited tree'
}
$dir=Join-Path $Fixture 'UndoFolderAdded'
Paste-Tree $dir
$recovery=Next-Recovery
Send-CopyHistory $undo
Wait-Status 'Copy undone'
Await-View Rust $dir 0
$extra=Join-Path $recovery 'Bundle\Second\Empty\later.bin'
[IO.File]::WriteAllText($extra,'keep')
Send-CopyHistory $redo
Wait-Status 'Copy changed'
if([IO.File]::ReadAllText($extra) -cne 'keep' -or [IO.Directory]::GetFileSystemEntries($dir).Length){
    throw 'Moved an expanded recovery tree'
}
if(!(Test-Tree $treeInput)){throw 'Original tree changed'}
Write-Host 'TREE PASS undo, empty folder, collision retry, redo selection, edited leaf and added recovery member'

# One root on each side. Include recovery directory creation and identical
# recursive parity checks. Check the preview list separately after timing.
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "UndoTree-$side-$trial"
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Paste-Tree $dir
            $recovery=Next-Recovery
            $bundle=Join-Path $dir 'Bundle'
            $timer.Start()
            if($side -eq 'Rust'){
                Send-CopyHistory $undo
            }else{
                $null=[IO.Directory]::CreateDirectory($recovery)
                $shell.NameSpace($recovery).MoveHere($bundle,0x414)
            }
            while($true){
                if([IO.Directory]::GetFileSystemEntries($dir).Length -eq 0 -and
                   (Test-Tree $recovery) -and (Test-Tree $treeInput)){break}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Folder recovery timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            if($side -eq 'Rust'){Wait-Status 'Copy undone'}
            Await-View Rust $dir 0
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoTree';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'UndoTree' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete folder recovery pairs'}
    Write-Host "TREE $side 5 directories 8x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}
