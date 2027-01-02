# Hosted Windows fixture. Both sides start with the same prepared eight items.
param($Root,$Rows)
$ErrorActionPreference='Stop'
$fixture=Join-Path $Root 'Transfer'
$source=Join-Path $fixture 'Input'
$held=Join-Path $fixture 'HeldCopy'
$conflict=Join-Path $fixture 'Existing'
foreach($dir in $source,$held,$conflict){$null=[IO.Directory]::CreateDirectory($dir)}
$expected=@{}
foreach($i in 1..8){
    $name="item$i.bin"
    $data=New-Object byte[] 4096
    $data[0]=$i
    $data[4095]=255-$i
    [IO.File]::WriteAllBytes((Join-Path $source $name),$data)
    $expected[$name]=[Convert]::ToBase64String($data)
}
# Only the owned dialog of this disposable preview qualifies. No global input.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CopyDialog {
 [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr window,uint command);
}
'@
function Answer-Conflict([int]$choice){
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        $box=[CopyDialog]::GetWindow($frames.Rust,6)
        if($box -ne [intptr]::Zero -and $box -ne $frames.Rust -and
           [CopyDialog]::GetWindow($box,4) -eq $frames.Rust -and [Nav]::IsWindowVisible($box)){
            $caption=[Text.StringBuilder]::new(96)
            $null=[Nav]::GetWindowText($box,$caption,96)
            $button=[Nav]::GetDlgItem($box,$choice)
            if($caption.ToString() -ceq 'Lacksan | Copy conflict' -and [Nav]::IsWindowEnabled($button)){
                if(![Nav]::PostMessage($box,0x111,[intptr]$choice,$button)){throw 'Conflict response failed'}
                return
            }
        }
        [Threading.Thread]::Sleep(1)
    }while($limit.ElapsedMilliseconds -lt 5000)
    throw 'Owned conflict dialog unavailable'
}
function Test-Keep($dir){
    $files=[IO.Directory]::GetFiles($dir)
    if($files.Length -ne 16){return $false}
    $seen=@{}
    foreach($path in $files){
        $name=[IO.Path]::GetFileName($path)
        try{
            if($expected.ContainsKey($name)){
                if([IO.File]::ReadAllText($path) -cne "keep-$name"){throw 'Original changed'}
                continue
            }
            $bytes=[IO.File]::ReadAllBytes($path)
        }catch [IO.IOException]{return $false}
        if($bytes.Length -ne 4096){return $false}
        $key="item$($bytes[0]).bin"
        if($seen.ContainsKey($key) -or [Convert]::ToBase64String($bytes) -cne $expected[$key]){return $false}
        $seen[$key]=$true
    }
    return $seen.Count -eq 8
}
function Send-Transfer([int]$message){
    if(![Nav]::PostMessage($lists.Rust,$message,[intptr]::Zero,[intptr]::Zero)){throw 'Transfer delivery failed'}
}
function Visit-Transfer($dir,$count){
    Set-AddressText $dir
    Send-Key $address 13
    Await-View Rust $dir $count
}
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
    # A directory notification may deliver the row before the edit worker
    # restores the address and selection. Require all three to converge.
    do{
        try{
            Assert-Address $dir
            if($selected){Assert-Selection $name}
            return
        }catch{
            if($watch.ElapsedMilliseconds -gt 5000){throw}
            [Threading.Thread]::Sleep(1)
        }
    }while($true)
}
function Test-Bytes($dir){
    if([IO.Directory]::GetFiles($dir).Length -ne 8){return $false}
    foreach($name in $expected.Keys){
        try{$bytes=[IO.File]::ReadAllBytes([IO.Path]::Combine($dir,$name))}
        catch [IO.IOException]{return $false}
        if([Convert]::ToBase64String($bytes) -cne $expected[$name]){return $false}
    }
    return $true
}
function Test-Tree($dir){
    if(![IO.Directory]::Exists([IO.Path]::Combine($dir,'Bundle'))){return $false}
    try{
        $entries=[IO.Directory]::GetFileSystemEntries($dir,'*',[IO.SearchOption]::AllDirectories)
        if($entries.Length -ne ($treeFolders.Count+$treeData.Count)){return $false}
        foreach($child in $treeFolders){
            if(![IO.Directory]::Exists([IO.Path]::Combine($dir,$child))){return $false}
        }
        foreach($name in $treeData.Keys){
            $bytes=[IO.File]::ReadAllBytes([IO.Path]::Combine($dir,$name))
            if([Convert]::ToBase64String($bytes) -cne $treeData[$name]){return $false}
        }
    }catch [IO.IOException]{return $false}
    return $true
}
function Test-PartialTree([switch]$FromClipboard) {
    $parent=Join-Path $fixture 'Interrupted'
    $nested=Join-Path $parent 'Pending\child'
    $output=Join-Path $fixture 'Rollback'
    $null=[IO.Directory]::CreateDirectory($nested)
    $null=[IO.Directory]::CreateDirectory($output)
    [IO.File]::WriteAllText((Join-Path $nested 'HeldLeaf.bin'),'partial')
    if($FromClipboard){
        Stage-ClipboardTree $parent 'Pending'
    }else{
        Visit-Transfer $parent 1
        [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
        Send-Transfer 0x301
        Wait-Status '1 ready to paste'
    }
    Visit-Transfer $output 0
    if($FromClipboard){Send-Transfer 0x8087}else{Send-Transfer 0x302}
    Wait-Probe 6
    if([IO.Directory]::Exists((Join-Path $output 'Pending')) -or
        [IO.Directory]::GetFiles($output,'HeldLeaf.bin',[IO.SearchOption]::AllDirectories).Length -ne 1){
        throw 'Unexpected visibility of staged folder'
    }
    Send-Key $lists.Rust 27
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]6)){throw 'Tree release failed'}
    Wait-Status 'Stopped, 0 copied'
    Await-View Rust $output 0
    if([IO.Directory]::GetFileSystemEntries($output).Length){throw 'Tree rollback left partial entries'}
    if([IO.File]::ReadAllText((Join-Path $nested 'HeldLeaf.bin')) -cne 'partial'){throw 'Cancel changed source'}
    Write-Host 'TREE PASS cancel after a staged leaf, rollback, source retained'
}
function Measure-Copy($kind,$prepared,$count){
    $shell=New-Object -ComObject Shell.Application
    $clipboardTree=$kind -eq 'ClipboardTree'
    $items=$shell.NameSpace($prepared).Items()
    if($items.Count -ne $count){throw 'Copy reference source mismatch'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $dest=Join-Path $fixture "$kind-$side-$trial"
            $null=[IO.Directory]::CreateDirectory($dest)
            if($clipboardTree){Stage-ClipboardTree $prepared 'Bundle'}
            # Keep a live preview watching the destination on both sides.
            $keepBoth=$kind -eq 'CopyKeep'
            if($keepBoth){
                foreach($name in $expected.Keys){[IO.File]::WriteAllText((Join-Path $dest $name),"keep-$name")}
                Visit-Transfer $dest 8
            }else{Visit-Transfer $dest 0}
            $folder=$shell.NameSpace($dest)
            $status='failed'
            $measurePhases=$side -eq 'Rust' -and $kind -eq 'GridCopy'
            $phases='Spawn','CopyFile','Receipt','Worker'
            if($measurePhases){
                foreach($phase in $phases){
                    if(![Nav]::SetProp($frames.Rust,"Lacksan.Copy.$phase",[intptr](-1))){throw 'Copy probe reset failed'}
                }
            }
            if($clipboardTree -and [ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Clipboard changed before paste'}
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try{
                if($side -eq 'Rust'){
                    if($clipboardTree -or $kind -eq 'ClipboardCopy'){Send-Transfer 0x8087}else{Send-Transfer 0x302}
                    if($keepBoth){Answer-Conflict 6}
                }elseif($clipboardTree){
                    $folder.Self.InvokeVerb('paste')
                }elseif($keepBoth){
                    $folder.CopyHere($items,0x41c) # FOF_RENAMEONCOLLISION plus existing flags
                }else{$folder.CopyHere($items,0x414)}
                while($true){
                    if($keepBoth){
                        if(Test-Keep $dest){break}
                    }elseif($clipboardTree -or $kind -eq 'CopyTree'){
                        if(Test-Tree $dest){break}
                    }elseif(Test-Bytes $dest){break}
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Copy parity timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $timer.Stop()
                if($side -eq 'Rust'){Wait-Status "$count copied"}
                if($clipboardTree){
                    Read-Export @((Join-Path $prepared 'Bundle'))
                    if(!(Test-Tree $prepared)){throw 'Clipboard tree source changed'}
                }
                if($measurePhases){
                    foreach($phase in $phases){
                        $us=[Nav]::GetProp($frames.Rust,"Lacksan.Copy.$phase").ToInt64()-1
                        if($us -lt 0){throw "Missing copy phase $phase"}
                        $Rows.Add([pscustomobject]@{operation="GridCopy$phase";variant=$side;trial=$trial;ms=($us/1000.0);status='ok'})
                    }
                }
                if($keepBoth){Await-View Rust $dest 16}
                else{Await-View Rust $dest $count}
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation=$kind;variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $kind -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete copy pairs'}
        Write-Host "COPY $kind $side byte parity 8x4096 n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'"') -PassThru
try{
    $apps=@{Rust=$app}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 10
        $app.Refresh()
        if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Copy preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=(Await-Control $frames.Rust 15)}
    $address=Await-Control $frames.Rust 12
    Await-View Rust $fixture 3
    Visit-Transfer $source 8
    $null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](7 -shl 16))
    Send-Transfer 0x301
    Wait-Status '8 ready to paste'

    # Hold only the probe worker before the first write. Escape must still work.
    Visit-Transfer $held 0
    Send-Transfer 0x302
    Wait-Probe 5
    Send-Key $lists.Rust 27
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Copy release failed'}
    Wait-Status 'Stopped, 0 copied'
    if([IO.Directory]::GetFiles($held).Length){throw 'Cancelled copy wrote files'}

    $keep=Join-Path $conflict 'item1.bin'
    [IO.File]::WriteAllText($keep,'retain')
    Visit-Transfer $conflict 1
    Send-Transfer 0x302
    Answer-Conflict 7
    Wait-Status '7 copied, 1 skipped'
    Await-View Rust $conflict 8
    if([IO.File]::ReadAllText($keep) -cne 'retain'){throw 'Conflict changed target'}
    Send-Transfer 0x302
    Answer-Conflict 7
    Wait-Status '0 copied, 8 skipped'
    Write-Host 'COPY PASS cancel before write, retain conflict, refresh listing and retry'

    Send-Transfer 0x302
    Answer-Conflict 2
    Wait-Status 'Stopped, 0 copied'
    if([IO.Directory]::GetFiles($conflict).Length -ne 8){throw 'Cancel changed files'}
    [IO.File]::WriteAllText((Join-Path $conflict 'item1 (2).bin'),'reserved')
    Await-View Rust $conflict 9
    Send-Transfer 0x302
    Answer-Conflict 6
    Wait-Status '8 copied'
    Await-View Rust $conflict 17
    if([IO.File]::ReadAllText($keep) -cne 'retain' -or
       [IO.File]::ReadAllText((Join-Path $conflict 'item1 (2).bin')) -cne 'reserved' -or
       [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $conflict 'item1 (3).bin'))) -cne $expected['item1.bin']){
        throw 'Keep Both numbered incorrectly'
    }
    Write-Host 'KEEP PASS native prompt, cancel, skip, apply to batch, numbered sibling'
    Measure-Copy 'CopyBytes' $source 8
    Measure-Copy 'CopyKeep' $source 8
    Test-PartialTree

    $treeInput=Join-Path $fixture 'TreeInput'
    $treeFolders=@('Bundle','Bundle\First','Bundle\Second','Bundle\Second\Deep','Bundle\Second\Empty')
    foreach($child in $treeFolders){$null=[IO.Directory]::CreateDirectory((Join-Path $treeInput $child))}
    $treeData=@{}
    foreach($i in 1..8){
        $name="item$i.bin"
        $relative=if($i -le 4){"Bundle\First\$name"}else{"Bundle\Second\Deep\$name"}
        [IO.File]::Copy((Join-Path $source $name),(Join-Path $treeInput $relative))
        $treeData[$relative]=$expected[$name]
    }
    Visit-Transfer $treeInput 1
    [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
    Send-Transfer 0x301
    Wait-Status '1 ready to paste'
    Visit-Transfer (Join-Path $treeInput 'Bundle\First') 4
    Send-Transfer 0x302
    Wait-Status '0 copied, 1 failed'
    if(!(Test-Tree $treeInput)){throw 'Descendant paste altered source'}
    Measure-Copy 'CopyTree' $treeInput 1
    # Last pair ends with a populated target. Retrying must skip the whole tree.
    Send-Transfer 0x302
    Answer-Conflict 7
    Wait-Status '0 copied, 1 skipped'
    $last=Join-Path $fixture 'CopyTree-Rust-10'
    Send-Transfer 0x302
    Answer-Conflict 6
    Wait-Status '1 copied'
    Await-View Rust $last 2
    foreach($name in 'Bundle','Bundle (2)'){
        $dir=Join-Path $last $name
        if(![IO.Directory]::Exists((Join-Path $dir 'Second\Empty'))){throw 'Missing empty folder'}
        foreach($file in $treeData.Keys){
            $path=[IO.Path]::Combine($dir,$file.Substring(7))
            if([Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -cne $treeData[$file]){throw 'Folder content changed'}
        }
    }
    Write-Host 'KEEP PASS original and numbered folder with nested byte parity'
    if(!(Test-Tree $treeInput)){throw 'Source tree changed'}
    Write-Host 'TREE PASS descendant refusal, nested byte parity, empty folder, conflict skip'
    & "$PSScriptRoot/rename-test.ps1" -Fixture $fixture -Rows $Rows
    & "$PSScriptRoot/copy-undo-test.ps1" -Fixture $fixture -Rows $Rows
}finally{Close-Host $app}
& "$PSScriptRoot/private-move-test.ps1" -Fixture (Join-Path $fixture 'PrivateMove') -Rows $Rows
& "$PSScriptRoot/private-batch-test.ps1" -Fixture (Join-Path $fixture 'BatchMove') -Rows $Rows
& "$PSScriptRoot/private-batch-test.ps1" -Fixture (Join-Path $fixture 'JournalMove') -Rows $Rows -Journal
& "$PSScriptRoot/clipboard-test.ps1" -Base (Join-Path $fixture 'ClipboardLab') -Rows $Rows -Prepared $source
& "$PSScriptRoot/grid-copy-test.ps1" -Base (Join-Path $fixture 'GridCopy') -Rows $Rows -Prepared $source
