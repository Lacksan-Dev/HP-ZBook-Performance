# Dot-sourced by the exchange probe while its hosted clipboard lease is active.
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$owned){return}
Close-Host $app
$fixture=Join-Path ([DropRead]::Expand($Base)) 'Folders'
$inputDir=Join-Path $fixture 'Input'
$bundle=Join-Path $inputDir 'Bundle'
foreach($child in $treeFolders){$null=[IO.Directory]::CreateDirectory((Join-Path $inputDir $child))}
foreach($relative in $treeData.Keys){
    [IO.File]::WriteAllBytes((Join-Path $inputDir $relative),[Convert]::FromBase64String($treeData[$relative]))
}
if(!(Test-Tree $inputDir)){throw 'Missing clipboard tree fixture'}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'" --clipboard-folders') -PassThru
$apps=@{Rust=$app}
$timer=[Diagnostics.Stopwatch]::StartNew()
do{
    Start-Sleep -Milliseconds 10
    $app.Refresh()
    if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Clipboard folder preview unavailable'}
}while($app.MainWindowHandle -eq [intptr]::Zero)
$frames=@{Rust=$app.MainWindowHandle}
$lists=@{Rust=(Await-Control $frames.Rust 15)}
$address=Await-Control $frames.Rust 12
Await-View Rust $fixture 1

function Stage-ClipboardTree($parent,$name){
    Visit-Transfer $parent 1
    Choose-Export $name
    $before=[ClipProbe]::GetClipboardSequenceNumber()
    if($before -ne $script:owned){throw 'Clipboard ownership changed before export'}
    Send-Transfer 0x8088
    Wait-Status 'Files on clipboard'
    Read-Export @((Join-Path $parent $name))
    if($before -eq $script:owned){throw 'Clipboard export retained old list'}
}
Stage-ClipboardTree $inputDir 'Bundle'
Visit-Transfer (Join-Path $bundle 'First') 4
Send-Transfer 0x8087
Wait-Status 'Check clipboard files'
if(!(Test-Tree $inputDir)){throw 'Recursive clipboard import modified source'}
Test-PartialTree -FromClipboard
Write-Host 'CLIP TREE PASS descendant refusal and staged cancellation'

# Both consumers receive a freshly exported list, outside each timed paste.
Measure-Copy 'ClipboardTree' $inputDir 1
$last=Join-Path $fixture 'ClipboardTree-Rust-10'
if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]0x5a,[intptr]1)){throw 'Folder undo delivery failed'}
Wait-Status 'Copy undone'
Await-View Rust $last 0
if([IO.Directory]::GetFileSystemEntries($last).Length){throw 'Clipboard folder undo incomplete'}
if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]0x59,[intptr]1)){throw 'Folder redo delivery failed'}
Wait-Status 'Copy restored'
Await-View Rust $last 1
if(!(Test-Tree $last)){throw 'Clipboard folder redo mismatch'}
# Revisit to dismiss the recovery notice before the probe paste.
Visit-Transfer $inputDir 1
Visit-Transfer $last 1
Send-Transfer 0x8087
Answer-Conflict 7
Wait-Status '0 copied, 1 skipped'
if(!(Test-Tree $last)){throw 'Conflict skip modified destination'}
Send-Transfer 0x8087
Answer-Conflict 6
Wait-Status '1 copied'
Await-View Rust $last 2
foreach($name in 'Bundle','Bundle (2)'){
    $dir=Join-Path $last $name
    if(![IO.Directory]::Exists((Join-Path $dir 'Second\Empty'))){throw 'Missing empty directory'}
    foreach($file in $treeData.Keys){
        $path=[IO.Path]::Combine($dir,$file.Substring(7))
        if([Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -cne $treeData[$file]){throw 'Clipboard conflict content mismatch'}
    }
}
if(!(Test-Tree $inputDir)){throw 'Clipboard folder source changed'}
Reset-TestClipboard
Write-Host 'CLIP TREE PASS Windows Shell paste, nested names and bytes, undo, redo, skip and keep both'
