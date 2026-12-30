# Invoked only from the hosted copy lab, sharing its preview and navigation helpers.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
function Start-RenameEdit($name){
    $index=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
    [Nav]::SelectFile($lists.Rust,$index)
    Send-Key $lists.Rust 0x71
    Wait-Status 'Enter to rename'
    Assert-Address $name
}
function Wait-Renamed($dir,$name,$count,[bool]$selected){
    $watch=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name).ToInt32() -lt 0){
        if($watch.ElapsedMilliseconds -gt 5000){throw 'Renamed item missing from list'}
        [Threading.Thread]::Sleep(1)
    }
    Await-View Rust $dir $count
    Assert-Address $dir
    if($selected){Assert-Selection $name}
}
$dir=Join-Path $Fixture 'Edit'
$nested=Join-Path $dir 'Folder.v1'
$null=[IO.Directory]::CreateDirectory($nested)
[IO.File]::WriteAllText((Join-Path $nested 'leaf'),'nested')
$old=Join-Path $dir 'sample.txt'
[IO.File]::WriteAllText($old,'original')
[IO.File]::WriteAllText((Join-Path $dir 'taken.txt'),'reserved')
Visit-Transfer $dir 3
$null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](1 -shl 16))
Send-Key $lists.Rust 0x71
Wait-Status 'Select one item'
Assert-Address $dir
Start-RenameEdit 'sample.txt'
if([Nav]::List($address,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne (6 -shl 16)){
    throw 'File stem selection'
}
Set-AddressText '..\escape'
Send-Key $address 13
Wait-Status 'Invalid name'
Set-AddressText 'taken.txt'
Send-Key $address 13
Wait-Status 'Name exists'
Send-Key $address 27
Wait-Status '3 items'
Assert-Address $dir
if([IO.File]::ReadAllText($old) -cne 'original' -or
   [IO.File]::ReadAllText((Join-Path $dir 'taken.txt')) -cne 'reserved'){throw 'Cancel or collision changed bytes'}

Start-RenameEdit 'sample.txt'
$unicode=([char]0x6771).ToString()+[char]0x4eac+'.txt'
Set-AddressText $unicode
[IO.File]::WriteAllText((Join-Path $dir 'AAA'),'inserted')
Await-View Rust $dir 4
Assert-Address $unicode
Send-Key $address 13
Wait-Renamed $dir $unicode 4 $true
$renamed=Join-Path $dir $unicode
if([IO.File]::Exists($old) -or [IO.File]::ReadAllText($renamed) -cne 'original'){throw 'Unicode rename changed bytes'}

Start-RenameEdit $unicode
Set-AddressText 'unexpected'
[IO.File]::Move($renamed,$old)
[IO.File]::WriteAllText($renamed,'replacement')
Send-Key $address 13
Wait-Status 'Source changed'
Send-Key $address 27
Wait-Status '5 items'
Await-View Rust $dir 5
if([IO.File]::ReadAllText($renamed) -cne 'replacement' -or
   [IO.File]::ReadAllText($old) -cne 'original'){throw 'Stale edit changed files'}

Start-RenameEdit 'Folder.v1'
if([Nav]::List($address,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne (9 -shl 16)){
    throw 'Directory selection'
}
Set-AddressText 'Archive.v2'
Send-Key $address 13
Wait-Renamed $dir 'Archive.v2' 5 $true
if([IO.Directory]::Exists($nested) -or
   [IO.File]::ReadAllText((Join-Path $dir 'Archive.v2\leaf')) -cne 'nested'){throw 'Directory rename parity'}
Write-Host 'RENAME PASS selection, cancel, traversal, collision, Unicode, live update, replacement and folder'

# Only the load probe accepts this frame-local Ctrl shortcut simulation.
function Send-HistoryKey([int]$key){
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]$key,[intptr]1)){throw 'History delivery failed'}
}
$undo=0x5a
$redo=0x59
$archive=Join-Path $dir 'Archive.v2'
# Another row is selected and the previous name is occupied. Leave both intact.
[Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'AAA'))
[IO.File]::WriteAllText($nested,'reserved')
Await-View Rust $dir 6
Send-HistoryKey $undo
Wait-Status 'Name exists'
if([IO.File]::ReadAllText($nested) -cne 'reserved' -or
   [IO.File]::ReadAllText((Join-Path $archive 'leaf')) -cne 'nested'){throw 'Undo collision changed data'}
[IO.File]::Move($nested,(Join-Path $dir 'reserved'))
Send-HistoryKey $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Folder.v1' 6 $true
if([IO.File]::ReadAllText((Join-Path $nested 'leaf')) -cne 'nested'){throw 'Undo lost child'}
Send-HistoryKey $redo
Wait-Status 'Rename redone'
Wait-Renamed $dir 'Archive.v2' 6 $true

# Replace the directory with another directory at exactly the same path.
$heldFolder=Join-Path $dir 'held'
[IO.Directory]::Move($archive,$heldFolder)
$null=[IO.Directory]::CreateDirectory($archive)
[IO.File]::WriteAllText((Join-Path $archive 'leaf'),'other')
Await-View Rust $dir 7
Send-HistoryKey $undo
Wait-Status 'Source changed'
if([IO.Directory]::Exists($nested) -or [IO.File]::ReadAllText((Join-Path $archive 'leaf')) -cne 'other' -or
    [IO.File]::ReadAllText((Join-Path $heldFolder 'leaf')) -cne 'nested'){throw 'Undo renamed a replacement'}
[IO.Directory]::Move($archive,(Join-Path $dir 'other'))
[IO.Directory]::Move($heldFolder,$archive)
Send-HistoryKey $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Folder.v1' 7 $true
Start-RenameEdit 'Folder.v1'
Set-AddressText 'Branch'
Send-Key $address 13
Wait-Renamed $dir 'Branch' 7 $true
Send-HistoryKey $redo
Wait-Status 'Nothing to redo'
Assert-Selection 'Branch'
Visit-Transfer (Join-Path $dir 'Branch') 1
Send-HistoryKey $undo
Wait-Status 'Nothing to undo'
if([IO.File]::ReadAllText((Join-Path $dir 'Branch\leaf')) -cne 'nested'){throw 'Branch lost child'}
Write-Host 'UNDO PASS collision retry, folder identity, replacement refusal, reselection, redo and scope'

# Alternate order, prepare both sides before timing, observe identical on-disk results.
$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $dir=Join-Path $Fixture "Rename-$side-$trial"
        $null=[IO.Directory]::CreateDirectory($dir)
        $old=Join-Path $dir 'Alpha'
        $next=Join-Path $dir 'Zulu'
        $other=Join-Path $dir 'Middle'
        [IO.File]::WriteAllText($old,'payload')
        [IO.File]::WriteAllText($other,'unchanged')
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Visit-Transfer $dir 2
            if($side -eq 'Rust'){
                Start-RenameEdit 'Alpha'
                Set-AddressText 'Zulu'
            }else{
                $folder=$shell.NameSpace($dir)
                $item=$folder.ParseName('Alpha')
                if(!$item){throw 'Missing Shell item'}
            }
            $timer.Start()
            if($side -eq 'Rust'){Send-Key $address 13}else{$item.Name='Zulu'}
            while($true){
                try{
                    if(![IO.File]::Exists($old) -and [IO.File]::ReadAllText($next) -ceq 'payload' -and
                       [IO.File]::ReadAllText($other) -ceq 'unchanged'){break}
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Rename timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            Wait-Renamed $dir 'Zulu' 2 ($side -eq 'Rust')
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='RenameFile';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
        # Reverse the same successful rename. The Shell reference uses a
        # prepared inverse operation, independent of Explorer's global undo.
        $timer.Reset()
        $status='failed'
        try{
            if($side -eq 'ShellCOM'){
                $item=$shell.NameSpace($dir).ParseName('Zulu')
                if(!$item){throw 'Missing inverse Shell item'}
            }
            $timer.Start()
            if($side -eq 'Rust'){Send-HistoryKey $undo}else{$item.Name='Alpha'}
            while($true){
                try{
                    if(![IO.File]::Exists($next) -and [IO.File]::ReadAllText($old) -ceq 'payload' -and
                       [IO.File]::ReadAllText($other) -ceq 'unchanged'){break}
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Undo timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            Wait-Renamed $dir 'Alpha' 2 ($side -eq 'Rust')
            if($side -eq 'Rust'){Wait-Status 'Rename undone'}
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='UndoRename';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($operationName in 'RenameFile','UndoRename'){
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $operationName -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw "Incomplete $operationName pairs"}
        Write-Host "RENAME $operationName $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
