# Exercise the system clipboard solely on a disposable GitHub-hosted runner.
param($Base,$Rows,$Prepared)
$ErrorActionPreference='Stop'
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted'){
    Write-Host 'CLIP skipped outside hosted Actions'
    return
}
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;
public static class ClipProbe {
 [DllImport("user32.dll")] public static extern int CountClipboardFormats();
 [DllImport("user32.dll")] public static extern bool OpenClipboard(System.IntPtr hwnd);
 [DllImport("user32.dll")] public static extern bool CloseClipboard();
 [DllImport("user32.dll")] static extern bool EmptyClipboard();
 public static bool Reset(uint expected){
  if(!OpenClipboard(System.IntPtr.Zero)) return false;
  try {
   if(expected==0 || GetClipboardSequenceNumber()!=expected)
    throw new System.InvalidOperationException("Clipboard ownership lost");
   return EmptyClipboard();
  } finally {CloseClipboard();}
 }
 [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
}
'@
if([ClipProbe]::CountClipboardFormats() -ne 0){
    Write-Host 'CLIP skipped occupied clipboard'
    return
}
$owned=[uint32]0
function Reset-TestClipboard {
    $limit=[Diagnostics.Stopwatch]::StartNew()
    while(![ClipProbe]::Reset($script:owned)){
        if($limit.ElapsedMilliseconds -gt 5000){throw 'Clipboard reset timeout'}
        [System.Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(2)
    }
    $script:owned=[ClipProbe]::GetClipboardSequenceNumber()
    if([ClipProbe]::CountClipboardFormats() -ne 0){throw 'Clipboard reset incomplete'}
}
function Publish-Files([string[]]$paths){
    if($script:owned -eq 0){
        if([ClipProbe]::CountClipboardFormats() -ne 0){throw 'Clipboard occupied'}
    }elseif([ClipProbe]::GetClipboardSequenceNumber() -ne $script:owned){throw 'Clipboard ownership lost'}
    $set=[Collections.Specialized.StringCollection]::new()
    $set.AddRange($paths)
    [System.Windows.Forms.Clipboard]::SetFileDropList($set)
    $script:owned=[ClipProbe]::GetClipboardSequenceNumber()
    if(!$script:owned -or [System.Windows.Forms.Clipboard]::GetFileDropList().Count -ne $paths.Length){
        throw 'File list publication failed'
    }
}
$fixture=$Base
$source=Join-Path $fixture 'Input'
$held=Join-Path $fixture 'HeldCopy'
$output=Join-Path $fixture 'Output'
foreach($dir in $source,$held,$output){$null=[IO.Directory]::CreateDirectory($dir)}
foreach($name in $expected.Keys){[IO.File]::Copy((Join-Path $Prepared $name),(Join-Path $source $name))}
$first=Join-Path $source 'item1.bin'
$outside=Join-Path $Prepared 'item2.bin'
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'" --clipboard-import') -PassThru
try{
    $apps=@{Rust=$app}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 10
        $app.Refresh()
        if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Clipboard preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=(Await-Control $frames.Rust 15)}
    $address=Await-Control $frames.Rust 12
    Await-View Rust $fixture 3
    Visit-Transfer $source 8
    [Nav]::SelectFile($lists.Rust,[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'item1.bin'))
    Send-Transfer 0x301
    Wait-Status '1 ready to paste'
    # The legacy import-only flag must never acquire write access.
    Send-Transfer 0x8088
    Visit-Transfer $output 0
    if([ClipProbe]::CountClipboardFormats() -ne 0){throw 'Import-only mode changed clipboard'}
    Publish-Files @($first,$outside)
    Send-Transfer 0x8087
    Wait-Status 'Check clipboard files'
    if([IO.Directory]::GetFileSystemEntries($output).Length){throw 'Partial clipboard import'}
    Visit-Transfer $held 0
    Publish-Files @($first)
    Send-Transfer 0x8087
    try{
        Wait-Probe 5
        Publish-Files @([IO.Directory]::GetFiles($source))
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Clipboard release failed'}
    }
    Wait-Status 'Clipboard changed'
    if([IO.Directory]::GetFileSystemEntries($held).Length){throw 'Stale import wrote files'}
    Write-Host 'CLIP PASS mixed scope and sequence change refused before writes'
    Measure-Copy 'ClipboardCopy' $source 8
    Visit-Transfer $output 0
    Send-Transfer 0x302
    Wait-Status '1 copied'
    Await-View Rust $output 1
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $output 'item1.bin'))) -cne $expected['item1.bin']){
        throw 'Private shelf changed'
    }
    $unicode=([string][char]0x8cc7)+[char]0x6599+' file.bin'
    $src=Join-Path $source $unicode
    $dst=Join-Path $output $unicode
    [IO.File]::Copy($first,$src)
    Publish-Files @($src)
    Send-Transfer 0x8087
    Await-View Rust $output 2
    Wait-Status '1 copied'
    Publish-Files @($outside)
    Send-Transfer 0x8087
    Wait-Status 'Check clipboard files'
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]0x5a,[intptr]1)){throw 'Undo delivery failed'}
    Wait-Status 'Copy undone'
    Await-View Rust $output 1
    if([IO.File]::Exists($dst)){throw 'Undo retained import'}
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]0x59,[intptr]1)){throw 'Redo delivery failed'}
    Wait-Status 'Copy restored'
    Await-View Rust $output 2
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes($dst)) -cne $expected['item1.bin']){throw 'Restored content mismatch'}
    if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Clipboard changed during import'}
    Write-Host 'CLIP PASS private shelf preserved, Unicode import, refusal preserved undo and redo'
    Close-Host $app
    . "$PSScriptRoot/clipboard-export-test.ps1"
}finally{
    try{
        if($owned -and [ClipProbe]::GetClipboardSequenceNumber() -eq $owned -and [ClipProbe]::CountClipboardFormats()){
            try{Reset-TestClipboard}catch{Write-Warning 'Clipboard cleanup unavailable on disposable host'}
        }
    }finally{Close-Host $app}
}
