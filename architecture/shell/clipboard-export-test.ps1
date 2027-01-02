# Dot-sourced by clipboard-test.ps1 inside its hosted-only clipboard lease.
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$owned){return}
function Choose-Export($name){
    $row=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
    if($row.ToInt32() -lt 0){throw 'Missing export row'}
    [Nav]::SelectFile($lists.Rust,$row)
    Assert-Selection $name
}
# The Shell verb may change the sequence before it releases the lock.
# Read CF_HDROP directly, without invoking the producer's OLE data object.
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class DropRead {
 [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr hwnd);
 [DllImport("user32.dll")] static extern bool CloseClipboard();
 [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
 [DllImport("shell32.dll", CharSet=CharSet.Unicode)]
 static extern uint DragQueryFileW(IntPtr drop,uint index,StringBuilder path,uint count);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
 static extern uint GetLongPathNameW(string path,StringBuilder buffer,uint size);
 public static string Expand(string path){
  var buffer=new StringBuilder(32768);
  uint length=GetLongPathNameW(path,buffer,32768);
  if(length==0 || length>=32768) throw new InvalidOperationException("Fixture path expansion failed");
  return buffer.ToString();
 }
 public static string[] TryPaths(){
  if(!OpenClipboard(IntPtr.Zero)) return null;
  try {
   var drop=GetClipboardData(15);
   if(drop==IntPtr.Zero) return null;
   uint count=DragQueryFileW(drop,uint.MaxValue,null,0);
   if(count==0 || count>4096) throw new InvalidOperationException("Invalid drop count");
   var paths=new string[count];
   for(uint i=0;i<count;i++){
    uint length=DragQueryFileW(drop,i,null,0);
    if(length==0 || length>32767) throw new InvalidOperationException("Invalid drop length");
    var name=new StringBuilder((int)length+1);
    if(DragQueryFileW(drop,i,name,length+1)!=length) throw new InvalidOperationException("Partial drop path");
    paths[i]=name.ToString();
   }
   return paths;
  } finally {CloseClipboard();}
 }
}
'@
function Read-Export([string[]]$paths){
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [System.Windows.Forms.Application]::DoEvents()
        $list=[DropRead]::TryPaths()
        if($null -ne $list){break}
        if($limit.ElapsedMilliseconds -gt 5000){throw 'Clipboard file list unavailable'}
        [Threading.Thread]::Sleep(1)
    }while($true)
    if($list.Length -ne $paths.Length){throw 'Export count mismatch'}
    # Compare expanded parents with Windows case rules but preserve the exact
    # Unicode leaf. No clipboard path outside the fixture is logged.
    foreach($path in $paths){
        $leaf=[IO.Path]::GetFileName($path)
        $matched=$false
        foreach($entry in $list){
            if(![string]::Equals([IO.Path]::GetFileName($entry),$leaf,[StringComparison]::Ordinal)){continue}
            if(![string]::Equals([DropRead]::Expand($entry),[DropRead]::Expand($path),[StringComparison]::OrdinalIgnoreCase)){
                throw 'Export parent mismatch'
            }
            $matched=$true
            break
        }
        if(!$matched){throw 'Export Unicode filename mismatch'}
    }
    $script:owned=[ClipProbe]::GetClipboardSequenceNumber()
}
function Measure-Export($path){
    $item=$shell.NameSpace($source).ParseName([IO.Path]::GetFileName($path))
    if(!$item){throw 'Missing Shell source'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            # Clear only the verified previous list, outside the timer.
            $status='setup-failed'
            $clock=[Diagnostics.Stopwatch]::new()
            try{
                if($side -eq 'Rust'){Choose-Export ([IO.Path]::GetFileName($path))}
                Reset-TestClipboard
                $previous=$script:owned
                $status='failed'
                $clock.Start()
                if($side -eq 'Rust'){Send-Transfer 0x8088}else{$item.InvokeVerb('copy')}
                while([ClipProbe]::GetClipboardSequenceNumber() -eq $previous){
                    if($clock.ElapsedMilliseconds -gt 5000){
                        $status='timeout'
                        if($side -eq 'Rust'){Wait-Status 'Files on clipboard'}
                        throw "Clipboard export timeout $side"
                    }
                    [System.Windows.Forms.Application]::DoEvents()
                    [Threading.Thread]::Sleep(1)
                }
                Read-Export @($path)
                $clock.Stop()
                if($side -eq 'Rust'){Wait-Status 'Files on clipboard'}
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation='ClipboardExport';variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq 'ClipboardExport' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete export pairs'}
        Write-Host "EXPORT $side Unicode path parity n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
# Use an independent fixture so later copy suites see the original input.
# TEMP can include an 8.3 alias. Start both producers at the long path.
$fixture=Join-Path ([DropRead]::Expand($Base)) 'Exchange'
$source=Join-Path $fixture 'Input'
$held=Join-Path $fixture 'HeldCopy'
$target=Join-Path $fixture 'Target'
foreach($dir in $source,$held,$target){$null=[IO.Directory]::CreateDirectory($dir)}
foreach($name in $expected.Keys){[IO.File]::Copy((Join-Path $Prepared $name),(Join-Path $source $name))}
$first=Join-Path $source 'item1.bin'
[IO.File]::Copy($first,(Join-Path $held 'item1.bin'))
$shell=New-Object -ComObject Shell.Application
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'" --clipboard-exchange') -PassThru
$apps=@{Rust=$app}
$timer=[Diagnostics.Stopwatch]::StartNew()
do{
    Start-Sleep -Milliseconds 10
    $app.Refresh()
    if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Clipboard exchange preview unavailable'}
}while($app.MainWindowHandle -eq [intptr]::Zero)
$frames=@{Rust=$app.MainWindowHandle}
$lists=@{Rust=(Await-Control $frames.Rust 15)}
$address=Await-Control $frames.Rust 12
Await-View Rust $fixture 3
Choose-Export 'Input'
Send-Transfer 0x8088
Wait-Status 'Check selected files'
if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Rejected folder changed clipboard'}
Visit-Transfer $held 1
Choose-Export 'item1.bin'
Send-Transfer 0x8088
try{
    Wait-Probe 5
    Publish-Files @($first)
}finally{
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Export release failed'}
}
Wait-Status 'Clipboard changed'
if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Export replaced newer data'}
Visit-Transfer $source 8
Choose-Export 'item1.bin'
Send-Transfer 0x301
Wait-Status '1 ready to paste'
$null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](7 -shl 16))
Send-Transfer 0x8088
Wait-Status 'Files on clipboard'
Read-Export ([IO.Directory]::GetFiles($source))
# Require the Windows Shell paste verb to consume the Rust clipboard data.
$folder=$shell.NameSpace($target)
$clock=[Diagnostics.Stopwatch]::StartNew()
$state='failed'
try{
    $folder.Self.InvokeVerb('paste')
    while(!(Test-Bytes $target)){
        if($clock.ElapsedMilliseconds -gt 8000){$state='timeout';throw 'Shell paste parity timeout'}
        [Threading.Thread]::Sleep(2)
    }
    $clock.Stop()
    if(!(Test-Bytes $source)){throw 'Shell paste changed sources'}
    $state='ok'
}finally{
    $Rows.Add([pscustomobject]@{operation='ClipboardShellPaste';variant='ShellCOM';trial=0;ms=$clock.Elapsed.TotalMilliseconds;status=$state})
}
# A shell consumer may publish a performed effect. Verify paths again.
Read-Export ([IO.Directory]::GetFiles($source))
Visit-Transfer $target 8
$private=Join-Path $fixture 'Private'
$null=[IO.Directory]::CreateDirectory($private)
Visit-Transfer $private 0
Send-Transfer 0x302
Wait-Status '1 copied'
Await-View Rust $private 1
if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $private 'item1.bin'))) -cne $expected['item1.bin']){throw 'Export altered private paste'}
Write-Host 'EXPORT PASS folder and stale refusal, Windows Shell paste, eight names and 32768 bytes, private shelf'
$sample=Join-Path $source $unicode
[IO.File]::Copy($first,$sample)
Visit-Transfer $source 9
Choose-Export $unicode
Reset-TestClipboard
if(![ClipProbe]::OpenClipboard([intptr]::Zero)){throw 'Clipboard contention setup failed'}
try{
    Send-Transfer 0x8088
    Wait-Status 'Clipboard busy'
    if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Busy clipboard changed'}
}finally{$null=[ClipProbe]::CloseClipboard()}
Wait-Status 'Files on clipboard'
Read-Export @($sample)
Write-Host 'EXPORT PASS contended clipboard retried with original selection'
Measure-Export $sample
Reset-TestClipboard
. "$PSScriptRoot/clipboard-folders-test.ps1"
