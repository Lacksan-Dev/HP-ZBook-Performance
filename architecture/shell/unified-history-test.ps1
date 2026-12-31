# Reuse the disposable copy preview and command-completion helpers.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
$name='Alpha'
$inputDir=Join-Path $Fixture 'UnifiedSource'
$dir=Join-Path $Fixture 'UnifiedHistory'
foreach($path in $inputDir,$dir){$null=[IO.Directory]::CreateDirectory($path)}
$original=Join-Path $inputDir $name
[IO.File]::Copy((Join-Path $source 'item1.bin'),$original)
$payload=$expected['item1.bin']
Visit-Transfer $inputDir 1
[Nav]::SelectFile($lists.Rust,[intptr]::Zero)
Send-Transfer 0x301
Wait-Status '1 ready to paste'
Paste-One $dir
$alpha=Join-Path $dir 'Alpha'
$zulu=Join-Path $dir 'Zulu'
Start-RenameEdit 'Alpha'
Set-AddressText 'Zulu'
Send-Key $address 13
Wait-Renamed $dir 'Zulu' 1 $true
Check-Payload $zulu

# Block the latest operation. The older paste must remain behind it.
[IO.File]::WriteAllText($alpha,'reserved')
Await-View Rust $dir 2
Send-CopyHistory $undo
Wait-Status 'Name exists'
if([IO.File]::ReadAllText($alpha) -cne 'reserved'){throw 'History overwrote competing name'}
Check-Payload $zulu
[IO.File]::Move($alpha,(Join-Path $Fixture 'ReservedUnified'))
Await-View Rust $dir 1
Send-CopyHistory $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Alpha' 1 $true
$parked=Join-Path (Next-Recovery) 'Alpha'
Invoke-HistoryStep $undo 'Copy undone' 0
Check-Payload $parked
Invoke-HistoryStep $redo 'Copy restored' 1
Assert-Selection 'Alpha'
Send-CopyHistory $redo
Wait-Status 'Rename redone'
Wait-Renamed $dir 'Zulu' 1 $true
Check-Payload $zulu
Send-CopyHistory $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Alpha' 1 $true
Write-Host 'UNIFIED PASS conflict retry, undo rename then paste, redo paste then rename and selection'

# Both sides operate on the same restored file. Reuse its recovery directory
# and prepare Shell COM outside the timer. Reset the name after each trial.
$shell=New-Object -ComObject Shell.Application
foreach($trial in 0..10){
    $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
    foreach($side in $order){
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try{
            Invoke-HistoryStep $undo 'Copy undone' 0
            Check-Payload $parked
            Invoke-HistoryStep $redo 'Copy restored' 1
            Assert-Selection 'Alpha'
            Check-Payload $alpha
            if($side -eq 'ShellCOM'){
                $item=$shell.NameSpace($dir).ParseName('Alpha')
                if(!$item){throw 'Missing restored Shell item'}
            }
            $timer.Start()
            if($side -eq 'Rust'){Send-CopyHistory $redo}else{$item.Name='Zulu'}
            while($true){
                try{
                    if(![IO.File]::Exists($alpha) -and [IO.File]::Exists($zulu)){
                        Check-Payload $zulu
                        Check-Payload $original
                        break
                    }
                }catch [IO.IOException]{}
                if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Restored rename timeout $side"}
                [Threading.Thread]::Sleep(1)
            }
            $timer.Stop()
            Wait-Renamed $dir 'Zulu' 1 ($side -eq 'Rust')
            if($side -eq 'Rust'){
                Wait-Status 'Rename redone'
                Send-CopyHistory $undo
                Wait-Status 'Rename undone'
            }else{
                $item=$shell.NameSpace($dir).ParseName('Zulu')
                if(!$item){throw 'Missing reset Shell item'}
                $item.Name='Alpha'
                $item=$null
            }
            Wait-Renamed $dir 'Alpha' 1 ($side -eq 'Rust')
            Check-Payload $alpha
            $status='ok'
        }finally{
            $Rows.Add([pscustomobject]@{operation='RedoRenameAfterPaste';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
}
foreach($side in 'Rust','ShellCOM'){
    $a=@($Rows|Where-Object {$_.operation -eq 'RedoRenameAfterPaste' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete unified history trials'}
    Write-Host "UNIFIED $side rename after restored paste n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
}

# Branch with another paste in place of a pending rename, then reverse
# direction and branch with a rename in place of a pending paste.
Send-Transfer 0x302
Answer-Conflict 6
Wait-Status '1 copied'
Await-View Rust $dir 2
Send-CopyHistory $redo
Wait-Status 'Nothing to redo'
Invoke-HistoryStep $undo 'Copy undone' 1
Start-RenameEdit 'Alpha'
Set-AddressText 'Branch'
Send-Key $address 13
Wait-Renamed $dir 'Branch' 1 $true
Send-CopyHistory $redo
Wait-Status 'Nothing to redo'
Send-CopyHistory $undo
Wait-Status 'Rename undone'
Wait-Renamed $dir 'Alpha' 1 $true
Invoke-HistoryStep $undo 'Copy undone' 0
Check-Payload $parked
Check-Payload $original
Write-Host 'UNIFIED PASS both branch directions preserve the common prefix'
